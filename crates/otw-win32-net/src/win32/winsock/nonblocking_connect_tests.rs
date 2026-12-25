//! A non-blocking stream socket's connect, replayed against what Windows
//! printed for `nb2045.c` (`testdata/nb2045-windows.txt`, the same on
//! Server 2025 and 2022, 64-bit and 32-bit): made non-blocking by
//! ioctlsocket(FIONBIO) or by WSAEventSelect(FD_CONNECT), connecting to a
//! loopback listener. It never succeeds in the call, even with the
//! listener there: -1 and WSAEWOULDBLOCK, then FD_CONNECT (error 0) and
//! the socket writable; a second connect WSAEISCONN. Chromium's network
//! service CHECKs that the call never returns 0 (#2045); OTW's hosted
//! runner connected in the call and said so.
//!
//! Not replayed: the probe's connects to a closed port (refused in the
//! call by the test's host, after the call on Windows).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::TcpListener;

use super::tests::outbound_sockets_permitted;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("testdata/nb2045-windows.txt");
const OUT: u32 = 0x6300;
const NE: u32 = 0x6400;
const ADDRESS: u32 = 0x6500;
const LEN: u32 = 0x6600;
const WRITE_SET: u32 = 0x9000;
const EXCEPT_SET: u32 = 0x9400;
const TIMEVAL: u32 = 0x9C00;
const FIONBIO: u32 = 0x8004_667E;
const FD_CONNECT: u32 = 0x10;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Probe {
    fn ws2(&mut self, name: &str, args: &[u32]) -> i32 {
        crate::win32::winsock::dispatch(&self.ctx, &mut self.m, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value as i32
    }

    /// The return and WSAGetLastError (0 for a call that worked).
    fn ret_err(&mut self, name: &str, args: &[u32]) -> String {
        let r = self.ws2(name, args);
        let error = if r < 0 { self.ctx.shared.borrow().ext.get::<super::WinSockState>().last_error } else { 0 };
        format!("{r}/{error}")
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    /// The probe's `one`: its line.
    fn one(&mut self, name: &str, event_select: bool, port: u16) -> String {
        let s = self.ws2("socket", &[2, 1, 6]) as u32;
        let event = self.ws2("WSACreateEvent", &[]) as u32;
        if event_select {
            self.ws2("WSAEventSelect", &[s, event, FD_CONNECT]);
        } else {
            self.m.write_u32(OUT, 1).unwrap();
            self.ws2("ioctlsocket", &[s, FIONBIO, OUT]);
        }
        let mut address = vec![2, 0];
        address.extend(port.to_be_bytes());
        address.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &address).unwrap();
        let mut line = format!("{name} connect={}", self.ret_err("connect", &[s, ADDRESS, 16]));
        if event_select {
            let w = self.k32("WaitForSingleObject", &[u64::from(event), 5000]);
            self.m.write_bytes(NE, &[0; 44]).unwrap();
            self.ws2("WSAEnumNetworkEvents", &[s, event, NE]);
            let events = self.m.read_u32(NE).unwrap();
            let fd_connect = self.m.read_u32(NE + 4 + 4 * 4).unwrap();
            line += &format!(" wait={w} events=0x{events:x} fdconnect={fd_connect}");
        }
        let size = self.m.ptr_size();
        for set in [WRITE_SET, EXCEPT_SET] {
            self.m.write_u32(set, 1).unwrap();
            self.m.write_ptr(set + size, u64::from(s)).unwrap();
        }
        self.m.write_u32(TIMEVAL, 5).unwrap();
        self.m.write_u32(TIMEVAL + 4, 0).unwrap();
        let selected = self.ws2("select", &[0, 0, WRITE_SET, EXCEPT_SET, TIMEVAL]);
        let writable = self.ws2("__WSAFDIsSet", &[s, WRITE_SET]);
        let failed = self.ws2("__WSAFDIsSet", &[s, EXCEPT_SET]);
        self.m.write_u32(LEN, 4).unwrap();
        self.ws2("getsockopt", &[s, 0xFFFF, 0x1007, OUT, LEN]);
        let soerror = self.m.read_u32(OUT).unwrap();
        line += &format!(" select={selected}/{writable}/{failed} soerror={soerror}");
        line += &format!(" again={}", self.ret_err("connect", &[s, ADDRESS, 16]));
        self.ws2("closesocket", &[s]);
        self.ws2("WSACloseEvent", &[event]);
        line
    }
}

#[test]
fn a_non_blocking_connect_to_a_listener_would_block_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Probe { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 };
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        for (name, event_select) in [("fionbio listening", false), ("eventselect listening", true)] {
            let line = p.one(name, event_select, port);
            let windows = WINDOWS.lines().find(|l| l.starts_with(&format!("{name} "))).unwrap();
            assert_eq!(line, windows, "{}", if x64 { "x64" } else { "x86" });
        }
    }
}
