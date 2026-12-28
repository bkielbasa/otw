//! `teb2494.c` (#2494) replayed in a 32-bit and a 64-bit process, line for
//! line against what Windows Server 2025 printed
//! (`testdata/teb2494-windows.txt`; Server 2022 and the x64 build the
//! same): a thread's last error where code with GetLastError and
//! SetLastError inline finds it, `fs:[0x34]` of a 32-bit thread and
//! `gs:[0x68]` of a 64-bit one, for a few calls, for two threads, and for
//! every step of a pipe server with a completion port (overlapped connect,
//! read, write, a client that goes, disconnect).
//!
//! A 32-bit process's was kept aside, never in the TEB: a program that
//! reads it inline had its own 0xDEADBEEF back after ConnectNamedPipe's
//! ERROR_IO_PENDING, took the call for failed and gave its pipe up.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("testdata/teb2494-windows.txt");

const NAME: u32 = 0x1000;
const N: u32 = 0x1400;
const BYTES: u32 = 0x1500;
const KEY: u32 = 0x1510;
const TAKEN: u32 = 0x1520;
const BUF: u32 = 0x1600;
const OVS: u32 = 0x1800;
const TEXT: u32 = 0x1A00;
/// The two threads' TEBs.
const TEBS: [u32; 2] = [0x2_0000, 0x3_0000];
/// What the probe sets inline before each call.
const DEAD: u32 = 0xDEAD;

struct Thread {
    memory: Sparse,
    ids: [u32; 2],
    /// Which of the two runs.
    on: usize,
}

impl GuestMemory for Thread {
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
        self.memory.1
    }
    fn current_thread(&self) -> u32 {
        self.ids[self.on]
    }
    fn current_tib(&self) -> u32 {
        TEBS[self.on]
    }
}

struct Program {
    ctx: ApiContext,
    m: Thread,
    x64: bool,
    lines: Vec<String>,
}

impl Program {
    /// A program for Windows NT (`needs_nt`) or, 32-bit, for Windows 95.
    fn new(x64: bool, nt: bool) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            (shared.x64, shared.needs_nt, shared.pid) = (x64, nt, crate::win32::tid::next_id());
        }
        let ids = [crate::win32::tid::next_id(), crate::win32::tid::next_id()];
        let mut m = Thread { memory: Sparse::new(if x64 { 8 } else { 4 }), ids, on: 0 };
        m.write_bytes(TEXT, b"abcde").unwrap();
        Self { ctx, m, x64, lines: Vec::new() }
    }

    fn in_teb(&self) -> u32 {
        self.m.current_tib() + if self.x64 { 0x68 } else { 0x34 }
    }

    /// The program's own SetLastError and GetLastError, inline.
    fn to_teb(&mut self, error: u32) {
        let at = self.in_teb();
        self.m.write_u32(at, error).unwrap();
    }

    fn teb(&mut self) -> u32 {
        let at = self.in_teb();
        self.m.read_u32(at).unwrap()
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = Args::from_wide(args, self.x64);
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// The probe's `say`: the last error as it is in the TEB, then as
    /// GetLastError has it.
    fn say(&mut self, what: &str, ret: u64) {
        let teb = self.teb();
        let gle = self.call("GetLastError", &[]);
        self.lines.push(format!("{what}: ret {ret} teb {teb} gle {gle}"));
    }

    /// One call after the inline SetLastError: TRUE or FALSE.
    fn step(&mut self, what: &str, name: &str, args: &[u64]) {
        self.to_teb(DEAD);
        let ret = self.call(name, args);
        self.say(what, ret);
    }

    /// One that returns a handle: whether it did.
    fn opens(&mut self, what: &str, name: &str, args: &[u64]) -> u64 {
        self.to_teb(DEAD);
        let handle = self.call(name, args);
        self.say(what, u64::from(handle != 0 && handle as u32 != u32::MAX));
        handle
    }

    /// GetQueuedCompletionStatus, which waits for nothing.
    fn took(&mut self, what: &str, port: u64) {
        self.m.write_u32(BYTES, DEAD).unwrap();
        self.m.write_ptr(KEY, u64::from(DEAD)).unwrap();
        self.m.write_ptr(TAKEN, 0).unwrap();
        self.to_teb(DEAD);
        let ret = self.call("GetQueuedCompletionStatus", &[port, BYTES.into(), KEY.into(), TAKEN.into(), 0]);
        self.say(what, ret);
        let (bytes, key) = (self.m.read_u32(BYTES).unwrap(), self.m.read_ptr(KEY).unwrap());
        let ov = match self.m.read_ptr(TAKEN).unwrap() {
            0 => -1,
            at => {
                assert_eq!((at - u64::from(OVS)) % self.ov_size(), 0, "{what}: an OVERLAPPED of the program's");
                ((at - u64::from(OVS)) / self.ov_size()) as i32
            }
        };
        let line = self.lines.last_mut().unwrap();
        *line = format!("{line} bytes {bytes} key {key:x} ov {ov}");
    }

    fn ov_size(&self) -> u64 {
        if self.x64 { 32 } else { 20 }
    }
}

fn run(x64: bool) -> Vec<String> {
    let mut p = Program::new(x64, true);
    p.call("SetLastError", &[1234]);
    p.say("set by call", 0);
    p.to_teb(4321);
    p.say("set inline", 0);
    p.m.write_bytes(NAME, b"C:\\teb2494-none\0").unwrap();
    p.to_teb(DEAD);
    let none = p.call("CreateFileA", &[NAME.into(), 0x8000_0000, 0, 0, 3, 0, 0]);
    p.say("fails", u64::from(none as u32 == u32::MAX));
    let event = p.call("CreateEventA", &[0, 1, 0, 0]);
    p.step("succeeds", "SetEvent", &[event]);
    // The second thread's is its own.
    p.to_teb(2222);
    p.m.on = 1;
    p.call("SetLastError", &[1111]);
    p.call("SetEvent", &[event]);
    p.m.on = 0;
    p.say("first own", 0);
    p.m.on = 1;
    p.say("thread own", 0);
    p.m.on = 0;

    let name = format!("\\\\.\\pipe\\teb2494-{}\0", crate::win32::tid::next_id());
    p.m.write_bytes(NAME, name.as_bytes()).unwrap();
    p.m.write_bytes(OVS, &[0; 96]).unwrap();
    let ovs: Vec<u64> = (0..3).map(|i| u64::from(OVS) + i * p.ov_size()).collect();
    let (n, buf, text) = (u64::from(N), u64::from(BUF), u64::from(TEXT));
    let open = [u64::from(NAME), 0xC000_0000, 0, 0, 3, 0, 0];
    let server = p.call("CreateNamedPipeA", &[NAME.into(), 0x4000_0003, 0, 1, 64, 64, 0, 0]);
    let port = p.opens("port", "CreateIoCompletionPort", &[server, 0, 0x123_4567, 0]);
    p.step("connect", "ConnectNamedPipe", &[server, ovs[0]]);
    p.took("connect none", port);
    let client = p.opens("open", "CreateFileA", &open);
    p.took("connect packet", port);
    p.step("read", "ReadFile", &[server, buf, 5, n, ovs[1]]);
    p.step("client write", "WriteFile", &[client, text, 5, n, 0]);
    p.took("read packet", port);
    p.step("write", "WriteFile", &[server, text, 3, n, ovs[2]]);
    p.took("write packet", port);
    p.step("client read", "ReadFile", &[client, buf, 3, n, 0]);
    p.step("connect again", "ConnectNamedPipe", &[server, ovs[0]]);
    p.took("connect again none", port);
    p.step("read ending", "ReadFile", &[server, buf, 5, n, ovs[1]]);
    p.step("client close", "CloseHandle", &[client]);
    p.took("read ending packet", port);
    p.step("read broken", "ReadFile", &[server, buf, 5, n, ovs[1]]);
    p.took("read broken none", port);
    p.step("disconnect", "DisconnectNamedPipe", &[server]);
    p.step("read disconnected", "ReadFile", &[server, buf, 5, n, ovs[1]]);
    p.step("write disconnected", "WriteFile", &[server, text, 3, n, ovs[2]]);
    p.took("disconnected none", port);
    p.step("connect second", "ConnectNamedPipe", &[server, ovs[0]]);
    let client = p.call("CreateFileA", &open);
    p.took("connect second packet", port);
    p.call("CloseHandle", &[client]);
    p.call("CloseHandle", &[server]);
    p.lines
}

fn replay(x64: bool) {
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
    let otw = run(x64);
    let wrong: Vec<String> = windows.iter().zip(&otw).filter(|(w, o)| **w != o.as_str()).map(|(w, o)| format!("Windows {w}\nOTW     {o}")).collect();
    assert_eq!(windows.len(), otw.len());
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_32_bit_threads_last_error_is_in_its_teb() {
    replay(false);
}

#[test]
fn a_64_bit_threads_last_error_is_in_its_teb() {
    replay(true);
}

/// Windows 95's thread block has something else there: left alone, and not
/// taken for a last error.
#[test]
fn a_windows_95_programs_thread_block_is_not_written() {
    let mut p = Program::new(false, false);
    p.to_teb(0x8123_4567);
    p.call("SetLastError", &[5]);
    assert_eq!(p.call("GetLastError", &[]), 5);
    assert_eq!(p.teb(), 0x8123_4567);
}
