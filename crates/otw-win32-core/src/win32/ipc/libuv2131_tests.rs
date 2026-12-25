//! `pipe2131.c` (#2131) replayed in a 64-bit process, line for line
//! against what Windows Server 2025 printed (`testdata/pipe2131-windows.txt`,
//! Server 2022 the same): libuv's reads of an overlapped pipe bound to a
//! completion port (a zero-byte ReadFile, its completion's Internal turned
//! into a Win32 error with RtlNtStatusToDosError) when the pipe's other
//! end closes: pending, after the close, with data left, and a pipe
//! opened without FILE_FLAG_OVERLAPPED (ReadFile, PeekNamedPipe,
//! NtReadFile). VS Code's agent host saw `read UNKNOWN` there. The
//! probe's `child-exit` shape (the end closed by a child's exit) is left
//! out: it needs a second process; it gave what `pending-zero` gives.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/pipe2131-windows.txt");

const NAME: u32 = 0x1_0000;
/// The read's byte count (`got`).
const GOT: u32 = 0x2000;
/// GetQueuedCompletionStatus's bytes, key and OVERLAPPED pointer.
const BYTES: u32 = 0x2100;
const KEY: u32 = 0x2108;
const WHICH: u32 = 0x2110;
/// PeekNamedPipe's bytes available.
const AVAIL: u32 = 0x2200;
/// NtReadFile's IO_STATUS_BLOCK.
const IOSB: u32 = 0x2300;
const O: u32 = 0x3000;
const BUF: u32 = 0x4000;

struct Round {
    ctx: ApiContext,
    m: Sparse,
    out: String,
    port: u32,
}

impl Round {
    fn call_in(&mut self, dll: &str, name: &str, args: &[u32]) -> (u32, u32) {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        self.ctx.shared.borrow_mut().last_error = 0;
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.map_or(outcome.value, |w| w as u32), self.ctx.shared.borrow().last_error)
    }

    fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        self.call_in("KERNEL32.dll", name, args)
    }

    /// The probe's `show`: a call's answer, its count and the OVERLAPPED.
    fn show(&mut self, label: &str, step: &str, (ret, gle): (u32, u32), overlapped: bool) {
        let got = self.m.read_u32(GOT).unwrap();
        let (internal, high) = if overlapped { (self.m.read_u64(O).unwrap() as u32, self.m.read_u64(O + 8).unwrap() as u32) } else { (0, 0) };
        let ret = u32::from(ret != 0);
        let gle = if ret != 0 { 0 } else { gle };
        writeln!(self.out, "{label} {step} ret={ret} gle={gle} got={got} internal={internal:08x} high={high}").unwrap();
    }

    /// The probe's `read_once`: an overlapped ReadFile of `size` bytes
    /// with a zeroed OVERLAPPED.
    fn read_once(&mut self, label: &str, step: &str, server: u32, size: u32) {
        self.m.write_bytes(O, &[0; 32]).unwrap();
        self.m.write_u32(GOT, 0xAAAA).unwrap();
        let r = self.call("ReadFile", &[server, BUF, size, GOT, O]);
        self.show(label, step, r, true);
    }

    /// The probe's `dequeue`: GetQueuedCompletionStatus, no waiting (the
    /// probe waited, for packets that were there or never came).
    fn dequeue(&mut self, label: &str) {
        self.m.write_u32(BYTES, 0xAAAA).unwrap();
        self.m.write_u64(KEY, 0).unwrap();
        self.m.write_u64(WHICH, 0).unwrap();
        let (ret, gle) = self.call("GetQueuedCompletionStatus", &[self.port, BYTES, KEY, WHICH, 0]);
        let ret = u32::from(ret != 0);
        let gle = if ret != 0 { 0 } else { gle };
        let (bytes, key, which) = (self.m.read_u32(BYTES).unwrap(), self.m.read_u64(KEY).unwrap(), self.m.read_u64(WHICH).unwrap());
        let internal = if which != 0 { self.m.read_u64(which as u32).unwrap() as u32 } else { 0 };
        let dos = if which != 0 { self.call_in("ntdll.dll", "RtlNtStatusToDosError", &[internal]).0 } else { 0 };
        let ours = u32::from(which == u64::from(O));
        writeln!(self.out, "{label} gqcs ret={ret} gle={gle} bytes={bytes} key={key:x} ours={ours} internal={internal:08x} dos={dos}").unwrap();
    }

    fn peek(&mut self, label: &str, server: u32) {
        self.m.write_u32(AVAIL, 0xAAAA).unwrap();
        let (ret, gle) = self.call("PeekNamedPipe", &[server, 0, 0, 0, AVAIL, 0]);
        let ret = u32::from(ret != 0);
        let gle = if ret != 0 { 0 } else { gle };
        writeln!(self.out, "{label}ret={ret} gle={gle} avail={}", self.m.read_u32(AVAIL).unwrap()).unwrap();
    }

    /// The probe's `make_pair`: a server end as libuv makes it and its
    /// client end; with `overlapped`, the server on a completion port.
    fn pair(&mut self, overlapped: bool) -> (u32, u32) {
        let name = format!("\\\\.\\pipe\\uv\\otw-pipe2131-{}\0", crate::win32::tid::next_id());
        self.m.write_bytes(NAME, name.as_bytes()).unwrap();
        // PIPE_ACCESS_DUPLEX | WRITE_DAC | FILE_FLAG_FIRST_PIPE_INSTANCE
        // (| FILE_FLAG_OVERLAPPED), a byte pipe, one instance.
        let mode = 3 | 0x4_0000 | 0x8_0000 | if overlapped { 0x4000_0000 } else { 0 };
        let server = self.call("CreateNamedPipeA", &[NAME, mode, 0, 1, 0x10000, 0x10000, 0, 0]).0;
        assert_ne!(server, u32::MAX);
        let client = self.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]).0;
        assert_ne!(client, u32::MAX);
        if overlapped {
            self.port = self.call("CreateIoCompletionPort", &[server, 0, 0x2131, 1]).0;
            assert_ne!(self.port, 0);
        }
        (server, client)
    }

    fn close(&mut self, server: u32) {
        self.call("CloseHandle", &[server]);
        if self.port != 0 {
            let port = std::mem::take(&mut self.port);
            self.call("CloseHandle", &[port]);
        }
    }
}

fn replay() -> String {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut r = Round { ctx, m: Sparse::new(8), out: String::new(), port: 0 };

    let (server, client) = r.pair(true);
    r.read_once("pending-zero", "read", server, 0);
    r.call("CloseHandle", &[client]);
    r.dequeue("pending-zero");
    r.m.write_u32(GOT, 0xAAAA).unwrap();
    let result = r.call("GetOverlappedResult", &[server, O, GOT, 0]);
    r.show("pending-zero", "gor", result, true);
    r.read_once("pending-zero", "again", server, 0);
    r.dequeue("pending-zero");
    r.close(server);

    let (server, client) = r.pair(true);
    r.call("CloseHandle", &[client]);
    r.read_once("late-zero", "read", server, 0);
    r.dequeue("late-zero");
    r.read_once("late-data", "read", server, 64);
    r.dequeue("late-data");
    r.close(server);

    let (server, client) = r.pair(true);
    r.m.write_bytes(BUF + 0x100, b"hello").unwrap();
    r.call("WriteFile", &[client, BUF + 0x100, 5, GOT, 0]);
    r.call("CloseHandle", &[client]);
    r.read_once("data-then-close", "zero", server, 0);
    r.dequeue("data-then-close");
    r.peek("data-then-close peek ", server);
    r.read_once("data-then-close", "data", server, 64);
    r.dequeue("data-then-close");
    r.read_once("data-then-close", "zero2", server, 0);
    r.dequeue("data-then-close");
    r.peek("data-then-close peek2 ", server);
    r.close(server);

    let (server, client) = r.pair(false);
    r.call("CloseHandle", &[client]);
    r.m.write_u32(GOT, 0xAAAA).unwrap();
    let read = r.call("ReadFile", &[server, BUF, 0, GOT, 0]);
    r.show("sync-zero", "read", read, false);
    r.m.write_u32(GOT, 0xAAAA).unwrap();
    let read = r.call("ReadFile", &[server, BUF, 64, GOT, 0]);
    r.show("sync-data", "read", read, false);
    r.peek("peek ", server);
    r.m.write_u64(IOSB, 0x1111).unwrap();
    r.m.write_u64(IOSB + 8, 0x2222).unwrap();
    let status = r.call_in("ntdll.dll", "NtReadFile", &[server, 0, 0, 0, IOSB, BUF, 64, 0, 0]).0;
    let (iosb, info) = (r.m.read_u32(IOSB).unwrap(), r.m.read_u64(IOSB + 8).unwrap());
    writeln!(r.out, "ntread status={status:08x} iosb={iosb:08x} info={info:x}").unwrap();
    r.close(server);
    r.out
}

#[test]
fn libuv_pipe_reads_after_the_other_end_closed_are_what_windows_gives() {
    let windows: String = WINDOWS.lines().filter(|line| !line.starts_with("child-exit")).map(|line| format!("{line}\n")).collect();
    assert_eq!(replay(), windows);
}
