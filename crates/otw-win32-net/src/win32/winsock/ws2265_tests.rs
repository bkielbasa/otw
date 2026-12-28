//! What the tests of WS2_32's rarer calls (#2265) share: the process of
//! `ws2265.c`, 32-bit or 64-bit, its guest listener on the loopback, and
//! what Windows printed. Guest calls go through the system call interface,
//! their stack arguments counted; a guest function called is noted
//! (`Calls`), not run.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::outbound_sockets_permitted;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::nt6::testing::{Calls, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/ws2265-windows.txt");

/// Where the tests put names, their lengths and texts, and buffers.
pub(super) const ADDRESS: u32 = 0x6000;
pub(super) const LENGTH: u32 = 0x6100;
pub(super) const TEXT: u32 = 0x6400;
pub(super) const BUF: u32 = 0x7000;
/// INVALID_SOCKET and SOCKET_ERROR.
pub(super) const NONE: u32 = u32::MAX;

/// What Windows printed for `label` (64-bit; the 32-bit line, `x86 `
/// before it, where it differs).
pub(super) fn windows(label: &str, x64: bool) -> String {
    let prefix = format!("{label} ");
    let x86 = format!("x86 {prefix}");
    let line = WINDOWS.lines().find(|line| !x64 && line.starts_with(&x86)).map(|line| &line[4..]);
    line.or_else(|| WINDOWS.lines().find(|line| line.starts_with(&prefix))).unwrap_or_else(|| panic!("{label}")).to_owned()
}

/// `test` in a 64-bit and a 32-bit process.
pub(super) fn both(test: impl Fn(bool)) {
    if outbound_sockets_permitted() {
        [true, false].into_iter().for_each(test);
    }
}

pub(super) struct Probe {
    pub(super) ctx: ApiContext,
    pub(super) m: Calls,
    pub(super) x64: bool,
    /// The guest's listener, and its port.
    pub(super) listener: u32,
    pub(super) port: u16,
}

impl Probe {
    /// Before WSAStartup.
    pub(super) fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let m = Calls::new(Sparse::new(if x64 { 8 } else { 4 }));
        Self { ctx, m, x64, listener: 0, port: 0 }
    }

    /// With a guest listener on the loopback.
    pub(super) fn listening(x64: bool) -> Self {
        let mut p = Self::new(x64);
        assert_eq!(p.ws2("WSAStartup", &[0x0202, 0x500]), 0);
        p.listener = p.bound();
        assert_eq!(p.ws2("listen", &[p.listener, 5]), 0);
        p.port = p.name_of(p.listener).1;
        p
    }

    /// A call as the program's import makes it (INVALID_SOCKET
    /// pointer-sized).
    pub(super) fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        assert_eq!(SystemCalls::arg_count(&self.ctx, dll, &import), Some(args.len()), "{name}'s arguments");
        let args = if self.x64 {
            Args::new(args.iter().map(|&a| if a == NONE { u64::MAX } else { u64::from(a) }).collect(), true)
        } else {
            Args::narrow(args)
        };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    pub(super) fn ws2(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("ws2_32.dll", name, args)
    }

    pub(super) fn error(&mut self) -> u32 {
        self.ws2("WSAGetLastError", &[])
    }

    pub(super) fn ptr(&self) -> u32 {
        self.m.ptr_size()
    }

    pub(super) fn tcp(&mut self) -> u32 {
        self.ws2("WSASocketW", &[2, 1, 6, 0, 0, 1])
    }

    pub(super) fn udp(&mut self) -> u32 {
        self.ws2("socket", &[2, 2, 0])
    }

    /// 127.0.0.1:`port` at ADDRESS.
    pub(super) fn address(&mut self, port: u16) {
        let mut name = vec![2, 0];
        name.extend(port.to_be_bytes());
        name.extend([127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        self.m.write_bytes(ADDRESS, &name);
    }

    /// `s` bound to a free port of the loopback.
    pub(super) fn bind(&mut self, s: u32) {
        self.address(0);
        assert_eq!(self.ws2("bind", &[s, ADDRESS, 16]), 0);
    }

    /// A TCP socket bound to a free port of the loopback.
    pub(super) fn bound(&mut self) -> u32 {
        let s = self.tcp();
        self.bind(s);
        s
    }

    /// getsockname: the address and the port.
    pub(super) fn name_of(&mut self, s: u32) -> ([u8; 4], u16) {
        self.m.write_u32(LENGTH, 16);
        assert_eq!(self.ws2("getsockname", &[s, ADDRESS, LENGTH]), 0);
        let name = self.m.read_bytes(ADDRESS, 8).unwrap();
        ([name[4], name[5], name[6], name[7]], u16::from_be_bytes([name[2], name[3]]))
    }

    /// `s` connected to the guest's listener.
    pub(super) fn connect(&mut self, s: u32) {
        self.address(self.port);
        assert_eq!(self.ws2("connect", &[s, ADDRESS, 16]), 0);
    }
}
