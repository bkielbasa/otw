//! BindIoCompletionCallback (#1246): `scripts/windows-oracle/bind1246.c`
//! replayed in a 32-bit and a 64-bit process, line for line against what
//! Windows printed, a file's and named pipes' overlapped I/O calling the
//! callback on a thread of the pool's (the sockets' lines are
//! `otw-win32-net`'s `winsock::ports_tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::own_code::testing::Noting;

/// The I/O objects (`pool_io`), in the same process.
#[path = "pool_io_tests.rs"]
mod pool_io_tests;

/// `bind1246.c`'s output on Windows Server 2025, 64-bit, but for its
/// pointer size and exit code (Server 2022's and the 32-bit builds' are
/// the same; runs in the notes).
const WINDOWS: &str = include_str!("../testdata/bind1246-windows.txt");

/// Lines OTW does not replay: the sockets' (another crate's, with rounds
/// iocp1517's, sock1529's, share1551's and dup1553's, #1517, #1529, #1551, #1553). (A
/// message longer than the reader's buffer, `pipe-read-more`, is replayed
/// since message pipes keep their messages, #1518.)
const NOT_REPLAYED: &[&str] = &["socket-", "iocp-", "sock-", "share-", "dup-", "fobj-", "ev-"];

/// Where the pool's callback threads start (`OTW_ThreadpoolCallback`).
const POOL_ENTRY: u32 = 0x7000_0410;
const SP: u32 = 0x6ad0_ff38;
const END: u64 = 0x7000_0010;
const NAME: u64 = 0x1_0000;
const PIPE: u64 = 0x1_0100;
const O: u64 = 0x3000;
const BUFFER: u64 = 0x8000;
const N: u64 = 0x2800;
const HANDLES: u64 = 0x2810;
const INVALID: u64 = u64::MAX;
const DEAD: u32 = 0xdead;

/// The probe's process: the probe's file, the callback `done`, what it
/// printed.
struct Me {
    ctx: ApiContext,
    m: Noting,
    drive: crate::win32::crt::TestDir,
    wide: bool,
    main: u32,
    /// The callback (above 4 GiB in a 64-bit process: passed whole).
    done: u64,
    /// The pool calls already run (their thread's parameters).
    seen: HashSet<u32>,
    calls: u32,
    lines: Vec<String>,
}

impl Me {
    fn new(wide: bool) -> Self {
        let drive = crate::win32::crt::TestDir::drive(if wide { "bind1246w" } else { "bind1246n" });
        ::std::fs::create_dir_all(drive.join("Bind1246")).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        let ctx = ApiContext { builtin: std::rc::Rc::new([(POOL_CALL.to_string(), POOL_ENTRY)].into_iter().collect()), ..ctx };
        let mut m = Noting::new(wide);
        m.thread = ctx.new_thread_id(1);
        m.write_bytes(NAME as u32, b"C:\\Bind1246\\bind1246.bin\0").unwrap();
        // A pipe name of each test's own: pipe names are the machine's,
        // and with one name the 32-bit and the 64-bit test, side by side,
        // opened each other's server ends, one test's reads taking the
        // other's writes and its callbacks (#1534).
        let pipe: &[u8] = if wide { b"\\\\.\\pipe\\bind1246w\0" } else { b"\\\\.\\pipe\\bind1246n\0" };
        m.write_bytes(PIPE as u32, pipe).unwrap();
        let main = m.thread;
        let done = if wide { 0x1_2345_6780 } else { 0x0040_1000 };
        Self { ctx, m, drive: drive, wide, main, done, seen: HashSet::new(), calls: 0, lines: Vec::new() }
    }

    /// KERNEL32's `name`, as the program's import calls it.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let import = crate::win32::ImportName::ByName(name.into());
        let mut remade = 0;
        let outcome = loop {
            self.m.suspended = false;
            let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
            // A call whose time slice was up (`sync::preempt`) came off
            // without a wait: the runner makes it again.
            if !self.m.suspended || self.ctx.shared.borrow().sync.waits_for_thread(self.m.thread) {
                break outcome;
            }
            remade += 1;
            assert!(remade < 10_000, "{name} never gets the CPU");
        };
        if self.wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) }
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// SetLastError, as the program calls it (a 64-bit process's is its
    /// TEB's).
    fn set_error(&mut self, code: u32) {
        self.call("SetLastError", &[u64::from(code)]);
    }

    fn ptr(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }

    /// The probe's reset: an OVERLAPPED of `offset`, no event.
    fn reset(&mut self, offset: u32) {
        self.m.write_bytes(O as u32, &[0; 32]).unwrap();
        let p = self.ptr();
        self.m.write_u32(O as u32 + 2 * p, offset).unwrap();
    }

    /// The callbacks the pool has made since the last look, each on its
    /// own thread: (error, bytes, OVERLAPPED, whether not on the main
    /// thread). The program's wait lets the process's pipes be looked at
    /// (`ipc::poll`, as the scheduler does).
    fn callbacks(&mut self) -> Vec<(u64, u64, u64, bool)> {
        crate::win32::ipc::poll(&self.ctx, &mut self.m);
        let mut keys: Vec<u32> = self.ctx.shared.borrow().sync.starts.values().filter(|s| s.0 == POOL_ENTRY).map(|s| s.1 as u32).collect();
        keys.retain(|key| !self.seen.contains(key));
        keys.sort_unstable();
        let mut made = Vec::new();
        for key in keys {
            self.seen.insert(key);
            self.m.thread = self.ctx.new_thread_id(2);
            self.m.at_entry(SP, END);
            self.m.resumed = None;
            self.m.resumed_full = None;
            crate::win32::nt::call(&self.ctx, &mut self.m, POOL_CALL, &[u64::from(key)]);
            let (at, args) = if self.wide {
                let full = self.m.resumed_full.clone().expect("the pool's thread goes on in the callback");
                (full.rip, [full.gpr[1], full.gpr[2], full.gpr[8]])
            } else {
                let resume = self.m.resumed.expect("the pool's thread goes on in the callback");
                let arg = |m: &mut Noting, i: u32| u64::from(m.read_u32(resume.esp + 4 * i).unwrap());
                assert_eq!(arg(&mut self.m, 0), u64::from(POOL_ENTRY), "returns into the pool");
                (u64::from(resume.eip), [arg(&mut self.m, 1), arg(&mut self.m, 2), arg(&mut self.m, 3)])
            };
            assert_eq!(at, self.done);
            made.push((args[0], args[1], args[2], self.m.thread != self.main));
            // It returns; its thread ends.
            self.m.returned(0);
            self.m.resumed = None;
            self.m.resumed_full = None;
            crate::win32::nt::call(&self.ctx, &mut self.m, POOL_CALL, &[0]);
            self.m.thread = self.main;
            self.calls += 1;
        }
        made
    }

    /// The probe's cb: what the I/O returned, and its callback.
    fn cb(&mut self, label: &str, ret: u64, error: u32) {
        let made = self.callbacks();
        assert!(made.len() <= 1, "{label}: one callback, not {made:x?}");
        let mut line = format!("{label} ret={} gle={} ", u32::from(ret != 0), if ret != 0 { 0 } else { error });
        match made.first() {
            None => line += "cb none",
            Some(&(err, bytes, ov, pool)) => {
                let internal = self.m.read_ptr(O as u32).unwrap();
                let same = if ov == O { "same" } else { "other" };
                line += &format!("cb err={err:#x} bytes={bytes} ov={same} pool={} internal={internal:#x}", u32::from(pool));
            }
        }
        self.lines.push(line);
    }

    /// I/O of `name` (ReadFile, WriteFile) with the OVERLAPPED at O, then
    /// its callback.
    fn io(&mut self, label: &str, name: &str, h: u64, offset: u32, bytes: &[u8], length: u64) {
        self.reset(offset);
        self.m.write_bytes(BUFFER as u32, bytes).unwrap();
        let ret = self.call(name, &[h, BUFFER, length, 0, O]);
        let error = self.error();
        self.cb(label, ret, error);
    }

    fn bind(&mut self, label: &str, h: u64, flags: u64) {
        self.set_error(DEAD);
        let ret = self.call("BindIoCompletionCallback", &[h, self.done, flags]);
        let error = if ret != 0 { 0 } else { self.error() };
        self.lines.push(format!("{label} ret={ret} gle={error}"));
    }

    fn open(&mut self, flags: u64) -> u64 {
        let h = self.call("CreateFileA", &[NAME, 0xC000_0000, 7, 0, 4, flags, 0]);
        assert_ne!(h as u32, u32::MAX);
        h
    }

    fn pipe(&mut self, open_mode: u64, pipe_mode: u64) -> u64 {
        let h = self.call("CreateNamedPipeA", &[PIPE, open_mode, pipe_mode, 4, 512, 512, 0, 0]);
        assert_ne!(h as u32, u32::MAX);
        h
    }

    fn client(&mut self, flags: u64) -> u64 {
        let h = self.call("CreateFileA", &[PIPE, 0xC000_0000, 0, 0, 3, flags, 0]);
        assert_ne!(h as u32, u32::MAX);
        h
    }

    /// A blocking write of `bytes` (no OVERLAPPED).
    fn write(&mut self, h: u64, bytes: &[u8]) {
        self.m.write_bytes(BUFFER as u32 + 0x100, bytes).unwrap();
        assert_eq!(self.call("WriteFile", &[h, BUFFER + 0x100, bytes.len() as u64, N, 0]), 1);
    }

    fn port_line(&mut self, label: &str, h: u64) {
        self.set_error(DEAD);
        let ret = self.call("CreateIoCompletionPort", &[h, 0, 1, 0]) != 0;
        let error = self.error();
        self.lines.push(format!("{label} ret={} gle={error}", u32::from(ret)));
    }
}

/// The probe's files().
fn files(me: &mut Me) {
    let _ = ::std::fs::remove_file(me.drive.join("Bind1246").join("bind1246.bin"));
    let h = me.open(0x4000_0000);
    me.bind("file-bind", h, 0);
    me.io("file-write", "WriteFile", h, 0, b"0123456789", 10);
    me.io("file-read", "ReadFile", h, 2, b"", 5);
    me.io("file-read-short", "ReadFile", h, 8, b"", 5);
    me.io("file-read-eof", "ReadFile", h, 100, b"", 5);
    me.io("file-read-at-end", "ReadFile", h, 10, b"", 5);

    let lock = me.open(0);
    assert_eq!(me.call("LockFile", &[lock, 0, 0, 4, 0]), 1);
    me.io("file-read-locked", "ReadFile", h, 0, b"", 3);
    me.io("file-write-locked", "WriteFile", h, 0, b"ab", 2);
    me.call("UnlockFile", &[lock, 0, 0, 4, 0]);
    me.call("CloseHandle", &[lock]);

    let event = me.call("CreateEventA", &[0, 1, 0, 0]);
    me.reset(0);
    let p = me.ptr();
    me.m.write_ptr(O as u32 + 2 * p + 8, event | 1).unwrap();
    me.m.write_bytes(BUFFER as u32, b"01").unwrap();
    let ret = me.call("WriteFile", &[h, BUFFER, 2, 0, O]);
    let error = me.error();
    me.cb("file-write-event-bit", ret, error);
    me.call("CloseHandle", &[event]);

    let ret = me.call("SetFileCompletionNotificationModes", &[h, 1]);
    me.lines.push(format!("file-skip-mode ret={ret}"));
    me.io("file-write-skip", "WriteFile", h, 0, b"01", 2);
    me.io("file-read-skip", "ReadFile", h, 0, b"", 2);
    me.io("file-read-eof-skip", "ReadFile", h, 100, b"", 2);

    me.bind("file-bind-again", h, 0);
    me.port_line("file-port-after", h);
    assert_eq!(me.call("DuplicateHandle", &[INVALID, h, INVALID, HANDLES, 0, 0, 2]), 1);
    let dup = me.m.read_ptr(HANDLES as u32).unwrap();
    me.bind("file-bind-duplicate", dup, 0);
    me.io("file-write-duplicate", "WriteFile", dup, 0, b"01", 2);
    me.call("CloseHandle", &[dup]);
    me.call("CloseHandle", &[h]);

    let plain = me.open(0);
    me.bind("file-bind-plain", plain, 0);
    me.call("CloseHandle", &[plain]);
    let other = me.open(0x4000_0000);
    me.port_line("file-port-before", other);
    me.bind("file-bind-ported", other, 0);
    me.call("CloseHandle", &[other]);
    let other = me.open(0x4000_0000);
    me.bind("file-bind-flags1", other, 1);
    me.bind("file-bind-flags1-again", other, 1);
    me.io("file-write-flags1", "WriteFile", other, 0, b"01", 2);
    me.call("CloseHandle", &[other]);
    let other = me.open(0x4000_0000);
    me.bind("file-bind-flags-high", other, 0x8000_0000);
    me.call("CloseHandle", &[other]);

    me.bind("bind-null", 0, 0);
    me.bind("bind-invalid", INVALID, 0);
    let event = me.call("CreateEventA", &[0, 1, 0, 0]);
    me.bind("bind-event", event, 0);
    me.call("CloseHandle", &[event]);
    let port = me.call("CreateIoCompletionPort", &[INVALID, 0, 0, 0]);
    me.bind("bind-port", port, 0);
    me.call("CloseHandle", &[port]);
    let other = me.open(0x4000_0000);
    me.set_error(DEAD);
    let ret = me.call("BindIoCompletionCallback", &[other, 0, 0]);
    let error = me.error();
    me.lines.push(format!("bind-null-function ret={ret} gle={error}"));
    me.call("CloseHandle", &[other]);
}

/// The probe's pipes().
fn pipes(me: &mut Me) {
    // PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED; PIPE_TYPE_MESSAGE |
    // PIPE_READMODE_MESSAGE.
    let server = me.pipe(0x4000_0003, 6);
    me.bind("pipe-bind", server, 0);
    me.reset(0);
    let ret = me.call("ConnectNamedPipe", &[server, O]);
    let error = me.error();
    me.lines.push(format!("pipe-connect-call ret={ret} gle={}", if ret != 0 { 0 } else { error }));
    let client = me.client(0);
    me.cb("pipe-connect", ret, error);

    me.reset(0);
    let ret = me.call("ReadFile", &[server, BUFFER, 64, 0, O]);
    let error = me.error();
    me.write(client, b"abcd");
    me.cb("pipe-read", ret, error);

    me.write(client, b"xyz");
    me.io("pipe-read-ready", "ReadFile", server, 0, b"", 64);
    me.write(client, b"0123456789");
    me.io("pipe-read-more", "ReadFile", server, 0, b"", 4);
    me.io("pipe-read-rest", "ReadFile", server, 0, b"", 64);
    me.io("pipe-write", "WriteFile", server, 0, b"hi", 2);
    me.call("ReadFile", &[client, BUFFER + 0x200, 64, N, 0]);

    for (label, cancel) in [("pipe-cancel", "CancelIoEx"), ("pipe-cancelio", "CancelIo")] {
        me.reset(0);
        let ret = me.call("ReadFile", &[server, BUFFER, 64, 0, O]);
        let error = me.error();
        let cancelled = me.call(cancel, &[server, O]);
        me.lines.push(format!("{label}-call ret={ret} gle={} cancel={cancelled}", if ret != 0 { 0 } else { error }));
        me.cb(label, ret, error);
    }

    me.reset(0);
    let ret = me.call("ReadFile", &[server, BUFFER, 64, 0, O]);
    let error = me.error();
    me.call("CloseHandle", &[client]);
    me.cb("pipe-broken", ret, error);
    me.io("pipe-read-after-broken", "ReadFile", server, 0, b"", 64);
    me.call("CloseHandle", &[server]);

    // The handle closed with a read pending.
    let server = me.pipe(0x4000_0003, 0);
    me.bind("pipe2-bind", server, 0);
    let client = me.client(0);
    me.reset(0);
    let ret = me.call("ConnectNamedPipe", &[server, O]);
    let error = me.error();
    me.cb("pipe2-connect-there", ret, error);
    me.reset(0);
    let ret = me.call("ReadFile", &[server, BUFFER, 64, 0, O]);
    let error = me.error();
    me.call("CloseHandle", &[server]);
    me.cb("pipe2-closed-pending", ret, error);
    me.call("CloseHandle", &[client]);

    // A server end without overlapped I/O; an overlapped client end.
    let server = me.pipe(3, 0);
    me.bind("pipe3-bind-plain-server", server, 0);
    let client = me.client(0x4000_0000);
    me.bind("pipe3-bind-client", client, 0);
    me.reset(0);
    let ret = me.call("ReadFile", &[client, BUFFER, 64, 0, O]);
    let error = me.error();
    me.write(server, b"q");
    me.cb("pipe3-client-read", ret, error);
    me.call("CloseHandle", &[client]);
    me.call("CloseHandle", &[server]);

    assert_eq!(me.call("CreatePipe", &[HANDLES, HANDLES + 8, 0, 0]), 1);
    let (read, write) = (u64::from(me.m.read_u32(HANDLES as u32).unwrap()), u64::from(me.m.read_u32(HANDLES as u32 + 8).unwrap()));
    me.bind("anon-bind", read, 0);
    me.call("CloseHandle", &[read]);
    me.call("CloseHandle", &[write]);
}

fn replays(wide: bool) {
    let mut me = Me::new(wide);
    files(&mut me);
    pipes(&mut me);
    let calls = me.calls;
    me.lines.push(format!("calls={calls}"));
    let skipped = |line: &str| NOT_REPLAYED.iter().any(|label| line.starts_with(label));
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !skipped(line)).collect();
    let ours: Vec<&str> = me.lines.iter().map(String::as_str).filter(|line| !skipped(line)).collect();
    for (ours, theirs) in ours.iter().zip(&windows) {
        assert_eq!(ours, theirs, "{} bits", me.ptr() * 8);
    }
    assert_eq!(ours.len(), windows.len(), "{} bits", me.ptr() * 8);
}

/// A 32-bit process's files and pipes bound with BindIoCompletionCallback
/// call it as on Windows: on a pool thread, with the OVERLAPPED's NTSTATUS,
/// the bytes moved and the OVERLAPPED; handles refused with Windows'
/// errors.
#[test]
fn bound_io_calls_back_as_on_windows_32_bit() {
    replays(false);
}

/// The same in a 64-bit process, its callback above 4 GiB called whole.
#[test]
fn bound_io_calls_back_as_on_windows_64_bit() {
    replays(true);
}

/// A program that takes its own port's packets is not changed: its port's
/// packets stay queued for GetQueuedCompletionStatus, only the pool's are
/// taken at once.
#[test]
fn a_programs_own_port_keeps_its_packets_beside_the_pools() {
    let mut me = Me::new(true);
    let _ = ::std::fs::remove_file(me.drive.join("Bind1246").join("bind1246.bin"));
    let bound = me.open(0x4000_0000);
    me.bind("bound", bound, 0);
    let own = me.open(0x4000_0000);
    let port = me.call("CreateIoCompletionPort", &[own, 0, 77, 0]);
    assert_ne!(port, 0);
    me.reset(0);
    me.m.write_bytes(BUFFER as u32, b"abc").unwrap();
    assert_eq!(me.call("WriteFile", &[own, BUFFER, 3, 0, O]), 1);
    assert!(me.callbacks().is_empty(), "no callback for the program's own port");
    assert_eq!(me.call("GetQueuedCompletionStatus", &[port, N, N + 8, N + 16, 0]), 1);
    assert_eq!((me.m.read_u32(N as u32), me.m.read_u64(N as u32 + 8), me.m.read_u64(N as u32 + 16)), (Some(3), Some(77), Some(O)));
    me.reset(0);
    assert_eq!(me.call("WriteFile", &[bound, BUFFER, 3, 0, O]), 1);
    assert_eq!(me.callbacks(), [(0, 3, O, true)]);
    // The pool's port has none queued for anyone to take.
    let pool = me.ctx.shared.borrow().timer_queues.io_port;
    assert!(me.ctx.shared.borrow().nt.ports.get(&pool).is_some_and(|queue| queue.is_empty()));
}
