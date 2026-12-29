//! WSAGetLastError per thread (`thread_error`), in both widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::Args, syscall::SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const ADDRESS: u32 = 0x6400;
const OUT: u32 = 0x6600;
const OV: u32 = 0x8000;
const THUNKS: u32 = 0x7F00_0000;
const WSAENOTSOCK: u32 = 10038;
const WSA_IO_PENDING: u32 = 997;

/// The process's memory, its calls made by thread `thread`.
struct ThreadMemory {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for ThreadMemory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

struct P {
    ctx: ApiContext,
    m: ThreadMemory,
    x64: bool,
}

impl P {
    fn new(x64: bool) -> Self {
        let (mut ctx, memory) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), THUNKS)].into_iter().collect());
        let mut p = Self { ctx, m: ThreadMemory { memory, thread: 1 }, x64 };
        assert_eq!(p.on(1, "ws2_32.dll", "WSAStartup", &[0x0202, 0x500]), 0);
        p
    }

    /// A call of thread `thread`.
    fn on(&mut self, thread: u32, dll: &str, name: &str, args: &[u64]) -> u32 {
        self.m.thread = thread;
        let import = ImportName::ByName(name.into());
        let outcome = if self.x64 {
            crate::win32::x64::call(&self.ctx, &mut self.m, dll, &import, &Args::new(args.to_vec(), true), 0)
        } else {
            let args: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::narrow(&args), 0)
        };
        let outcome = outcome.unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn ws2(&mut self, thread: u32, name: &str, args: &[u64]) -> u32 {
        self.on(thread, "ws2_32.dll", name, args)
    }

    fn last(&mut self, thread: u32) -> u32 {
        self.ws2(thread, "WSAGetLastError", &[])
    }
}

/// Another thread's call that waits leaves WSAEWOULDBLOCK in the shared
/// place as it gives up the lock, before it returns: MariaDB's listener
/// read that after its AcceptEx.
#[test]
fn a_waiting_calls_error_is_not_another_threads() {
    for x64 in [false, true] {
        let mut p = P::new(x64);
        assert_eq!(p.ws2(1, "closesocket", &[0xdead]), u32::MAX);
        crate::win32::winsock::set_last_error(&p.ctx, 10035);
        assert_eq!(p.last(1), WSAENOTSOCK, "x64 {x64}");
    }
}

#[test]
fn each_thread_has_its_own_last_error() {
    for x64 in [false, true] {
        let mut p = P::new(x64);
        assert_eq!(p.ws2(1, "closesocket", &[0xdead]), u32::MAX);
        // Another thread's call that succeeds, and one that sets its own.
        p.ws2(2, "socket", &[2, 1, 6]);
        p.ws2(2, "WSASetLastError", &[5]);
        assert_eq!(p.last(1), WSAENOTSOCK, "x64 {x64}");
        assert_eq!(p.last(2), 5, "x64 {x64}");
        assert_eq!(p.last(3), 0, "x64 {x64}");
    }
}

/// MariaDB's listener: AcceptEx pends, another thread's call succeeds, and
/// the listener reads WSA_IO_PENDING all the same.
#[test]
fn an_accept_that_pends_keeps_its_error_past_another_threads_call() {
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let listener = u64::from(p.ws2(1, "WSASocketA", &[2, 1, 6, 0, 0, 1]));
        p.m.write_bytes(ADDRESS, &[2, 0, 0, 0, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(p.ws2(1, "bind", &[listener, u64::from(ADDRESS), 16]), 0);
        assert_eq!(p.ws2(1, "listen", &[listener, 8]), 0);
        let accept = u64::from(p.ws2(1, "WSASocketA", &[2, 1, 6, 0, 0, 1]));
        p.m.write_bytes(OV, &[0; 32]).unwrap();
        let args = [listener, accept, u64::from(OUT), 0, 32, 32, u64::from(OUT + 64), u64::from(OV)];
        assert_eq!(p.on(1, "mswsock.dll", "AcceptEx", &args), 0);
        p.ws2(2, "socket", &[2, 1, 6]);
        assert_eq!(p.last(1), WSA_IO_PENDING, "x64 {x64}");
        assert_eq!(p.ws2(1, "closesocket", &[listener]), 0);
    }
}
