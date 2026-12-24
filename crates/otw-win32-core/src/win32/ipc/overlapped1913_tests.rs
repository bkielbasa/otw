//! `pipe1913.c` (#1913) replayed in a 32-bit and a 64-bit process, line for
//! line against what Windows printed (`testdata/pipe1913-windows.txt`, the
//! same on x86 and x64): an overlapped ConnectNamedPipe whose client is
//! already there, and GetOverlappedResult of an OVERLAPPED still pending
//! whose event the program set itself (CPython's multiprocessing.Pipe).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/pipe1913-windows.txt");

const NAME: u32 = 0x1_0000;
const N: u32 = 0x2000;
const O: u32 = 0x3000;

struct Round {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    out: String,
}

impl Round {
    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.map_or(outcome.value, |w| w as u32), self.ctx.shared.borrow().last_error)
    }

    fn size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn show(&mut self, label: &str, (ret, err): (u32, u32), n: u32) {
        let internal = self.m.read_ptr(O).unwrap();
        let high = self.m.read_ptr(O + self.size()).unwrap();
        writeln!(self.out, "{label} -> ret={} err={err} internal={internal:#x} high={high} n={n}", u32::from(ret != 0)).unwrap();
    }

    /// GetOverlappedResult(server, O, &n, wait) with n set to 77 first.
    fn result(&mut self, label: &str, server: u32, wait: u32) {
        self.m.write_u32(N, 77).unwrap();
        self.ctx.shared.borrow_mut().last_error = 0;
        let r = self.call("GetOverlappedResult", &[server, O, N, wait]);
        let n = self.m.read_u32(N).unwrap();
        self.show(label, r, n);
    }

    /// A zeroed OVERLAPPED with `event` as its event.
    fn overlapped(&mut self, event: u32) {
        let size = self.size();
        self.m.write_bytes(O, &[0; 32]).unwrap();
        self.m.write_ptr(O + 2 * size + 8, u64::from(event)).unwrap();
    }
}

fn replay(x64: bool) -> String {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let mut r = Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new() };
    let name = format!("\\\\.\\pipe\\otw-pipe1913-{}\0", crate::win32::tid::next_id());
    r.m.write_bytes(NAME, name.as_bytes()).unwrap();
    let size = r.size();

    let server = r.call("CreateNamedPipeA", &[NAME, 0x4008_0003, 6, 1, 0x10000, 0x10000, 0, 0]).0;
    assert_ne!(server, u32::MAX);
    let client = r.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0]).0;
    writeln!(r.out, "client {}", if client == u32::MAX { "failed" } else { "open" }).unwrap();

    let event = r.call("CreateEventA", &[0, 1, 0, 0]).0;
    r.overlapped(event);
    r.ctx.shared.borrow_mut().last_error = 0;
    let connect = r.call("ConnectNamedPipe", &[server, O]);
    r.show("connect-connected", connect, 0);
    let set = sync::event_is_set(&r.ctx.shared.borrow().sync, event);
    writeln!(r.out, "event after connect: {}", if set { "set" } else { "clear" }).unwrap();
    r.result("result-nowait", server, 0);
    r.call("SetEvent", &[event]);
    r.result("result-wait-event-set", server, 1);

    let event = r.call("CreateEventA", &[0, 1, 1, 0]).0;
    r.overlapped(event);
    r.m.write_ptr(O, STATUS_PENDING).unwrap();
    r.m.write_ptr(O + size, 5).unwrap();
    r.result("hand-pending-event-set", server, 1);
    r.call("ResetEvent", &[event]);
    r.result("hand-pending-nowait", server, 0);
    r.m.write_ptr(O, STATUS_PIPE_BROKEN).unwrap();
    r.call("SetEvent", &[event]);
    r.result("hand-broken", server, 1);

    r.call("CloseHandle", &[client]);
    r.call("CloseHandle", &[server]);
    r.out
}

#[test]
fn an_overlapped_connect_s_result_is_what_windows_gives_32_bit() {
    assert_eq!(replay(false), WINDOWS);
}

#[test]
fn an_overlapped_connect_s_result_is_what_windows_gives_64_bit() {
    assert_eq!(replay(true), WINDOWS);
}
