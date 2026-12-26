//! Which I/O calls set the last error when they succeed (#2336):
//! `ovgle2336.c`'s calls, made by a 32-bit and a 64-bit process of the
//! test's own after SetLastError(0xdead), print what the program printed
//! on Windows Server 2025 and 2022 (x64 and x86 builds alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;
use ::std::fmt::Write;

/// `scripts/windows-oracle/ovgle2336.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("testdata/ovgle2336-windows.txt");

/// The lines a test without a CPU cannot make: a completion routine is
/// the program's code, run by an alertable wait.
const NEEDS_A_CPU: &[&str] = &["ov-file sleep alertable ", "ov-file sleep alertable again "];

const INVALID: u32 = u32::MAX;
const PATH: u32 = 0x1000;
const PIPE: u32 = 0x1400;
const N: u32 = 0x1800;
const OUT: u32 = 0x1840;
const BUFFER: u32 = 0x1900;
const TEXT: u32 = 0x1A00;
const OV: u32 = 0x2000;
const OV2: u32 = 0x2100;
const ENTRIES: u32 = 0x2200;
const ROUTINE: u64 = 0x40_1000;
const OVERLAPPED_FLAG: u64 = 0x4000_0000;

struct Process {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    x64: bool,
    out: String,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Self { ctx, m: crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new() }
    }

    /// KERNEL32's `name` after SetLastError(0xdead): its value and the
    /// last error.
    fn call(&mut self, name: &str, args: &[u64]) -> (u32, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        if self.x64 {
            // (A 64-bit thread's is in its TEB.)
            let teb = self.m.current_tib();
            self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0xdead).unwrap();
        }
        let name_= crate::win32::ImportName::ByName(name.into());
        let value = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &name_, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}")).value;
        (value as u32, self.ctx.shared.borrow().last_error)
    }

    /// The probe's ASK.
    fn ask(&mut self, label: &str, name: &str, args: &[u64]) -> u32 {
        let (ret, gle) = self.call(name, args);
        writeln!(self.out, "{label} ret={ret} gle={gle}").unwrap();
        ret
    }

    fn text(&mut self, text: &str) -> u64 {
        self.m.write_bytes(TEXT, text.as_bytes()).unwrap();
        u64::from(TEXT)
    }

    /// An OVERLAPPED of zeros at `at` with `event` and `offset`.
    fn overlapped(&mut self, at: u32, event: u32, offset: u32) -> u64 {
        let ptr = self.m.ptr_size();
        self.m.write_bytes(at, &[0; 32]).unwrap();
        self.m.write_u32(at + 2 * ptr, offset).unwrap();
        self.m.write_ptr(at + 2 * ptr + 8, u64::from(event)).unwrap();
        u64::from(at)
    }

    fn set_internal(&mut self, at: u32, status: u32) {
        // (As the probe's assignment of an unsigned constant.)
        self.m.write_ptr(at, u64::from(status)).unwrap();
    }

    fn n(&mut self) -> u32 {
        self.m.read_u32(N).unwrap()
    }
}

fn ovgle2336(me: &mut Process) {
    let (n, buffer) = (u64::from(N), u64::from(BUFFER));
    me.m.write_bytes(PATH, b"C:\\ovgle2336.data\0").unwrap();
    // (A name of its own: the 32-bit and 64-bit tests run at once, and the
    // pipe has one instance, #2382.)
    let pipe = if me.x64 { "\\\\.\\pipe\\otw-ovgle2336-w\0" } else { "\\\\.\\pipe\\otw-ovgle2336-n\0" };
    me.m.write_bytes(PIPE, pipe.as_bytes()).unwrap();
    let path = u64::from(PATH);

    // A file opened for overlapped I/O.
    let file = u64::from(me.call("CreateFileA", &[path, 0xC000_0000, 7, 0, 2, OVERLAPPED_FLAG, 0]).0);
    assert_ne!(file as u32, INVALID);
    let event = me.call("CreateEventA", &[0, 1, 0, 0]).0;
    let ov = me.overlapped(OV, event, 0);
    let text = me.text("0123456789");
    let (ok, gle) = me.call("WriteFile", &[file, text, 10, 0, ov]);
    let how = match (ok, gle) {
        (0, 997) => "pending",
        (0, _) => "failed",
        (_, 0xdead) => "done, gle left",
        _ => "done, gle set",
    };
    writeln!(me.out, "ov-file write {how}").unwrap();
    me.m.write_u32(N, 77).unwrap();
    me.ask("ov-file result wait", "GetOverlappedResult", &[file, ov, n, 1]);
    let count = me.n();
    writeln!(me.out, "ov-file result n={count}").unwrap();
    me.ask("ov-file result again", "GetOverlappedResult", &[file, ov, n, 0]);
    me.ask("ov-file result ex", "GetOverlappedResultEx", &[file, ov, n, 0, 0]);
    me.ask("ov-file result ex alertable", "GetOverlappedResultEx", &[file, ov, n, 100, 1]);
    let ov = me.overlapped(OV, event, 0);
    me.call("ReadFile", &[file, buffer, 4, 0, ov]);
    me.ask("ov-file read result", "GetOverlappedResult", &[file, ov, n, 1]);
    // A read at the end of the file.
    let ov = me.overlapped(OV, event, 10);
    let (ok, gle) = me.call("ReadFile", &[file, buffer, 4, 0, ov]);
    let how = match (ok, gle) {
        (0, 997) => "pending",
        (0, 38) => "eof",
        (0, _) => "failed",
        _ => "done",
    };
    writeln!(me.out, "ov-file read at end {how}").unwrap();
    me.ask("ov-file read at end result", "GetOverlappedResult", &[file, ov, n, 1]);
    // An OVERLAPPED no call was made with.
    let ov2 = me.overlapped(OV2, 0, 0);
    me.ask("zero overlapped result", "GetOverlappedResult", &[file, ov2, n, 0]);
    me.set_internal(OV2, 0x103);
    me.ask("pending overlapped result", "GetOverlappedResult", &[file, ov2, n, 0]);
    me.ask("pending overlapped result ex", "GetOverlappedResultEx", &[file, ov2, n, 0, 0]);
    me.set_internal(OV2, 0xC000_0011);
    me.ask("eof overlapped result", "GetOverlappedResult", &[file, ov2, n, 0]);
    me.set_internal(OV2, 0x8000_0005);
    me.ask("overflow overlapped result", "GetOverlappedResult", &[file, ov2, n, 0]);
    me.set_internal(OV2, 0xC000_0120);
    me.ask("cancelled overlapped result", "GetOverlappedResult", &[file, ov2, n, 0]);
    me.set_internal(OV2, 0);
    me.ask("zero overlapped bad handle", "GetOverlappedResult", &[0x7FF8, ov2, n, 0]);
    me.ask("ov-file cancel none", "CancelIo", &[file]);
    me.ask("ov-file cancel ex none", "CancelIoEx", &[file, 0]);
    me.ask("ov-file flush", "FlushFileBuffers", &[file]);
    let ov = me.overlapped(OV, event, 0);
    me.ask("ov-file lock", "LockFileEx", &[file, 2, 0, 4, 0, ov]);
    me.ask("ov-file unlock", "UnlockFileEx", &[file, 0, 4, 0, ov]);
    let ov = me.overlapped(OV, 0, 0);
    let text = me.text("ab");
    me.ask("ov-file write ex", "WriteFileEx", &[file, text, 2, ov, ROUTINE]);
    let ov = me.overlapped(OV, 0, 0);
    me.ask("ov-file read ex", "ReadFileEx", &[file, buffer, 2, ov, ROUTINE]);
    me.call("CloseHandle", &[file]);

    // A file opened without.
    let plain = u64::from(me.call("CreateFileA", &[path, 0xC000_0000, 7, 0, 3, 0, 0]).0);
    let text = me.text("abcd");
    me.ask("file write", "WriteFile", &[plain, text, 4, n, 0]);
    me.ask("file seek", "SetFilePointer", &[plain, 0, 0, 0]);
    // (The distance is two arguments of a 32-bit program's.)
    let seek: &[u64] = if me.x64 { &[plain, 0, 0, 0] } else { &[plain, 0, 0, 0, 0] };
    me.ask("file seek ex", "SetFilePointerEx", seek);
    me.ask("file read", "ReadFile", &[plain, buffer, 4, n, 0]);
    me.ask("file seek end", "SetFilePointer", &[plain, 0, 0, 2]);
    me.ask("file read at end", "ReadFile", &[plain, buffer, 4, n, 0]);
    let count = me.n();
    writeln!(me.out, "file read at end n={count}").unwrap();
    me.ask("file size", "GetFileSize", &[plain, 0]);
    me.ask("file size ex", "GetFileSizeEx", &[plain, u64::from(OUT)]);
    me.ask("file type", "GetFileType", &[plain]);
    me.ask("file flush", "FlushFileBuffers", &[plain]);
    me.ask("file set end", "SetEndOfFile", &[plain]);
    me.ask("file lock", "LockFile", &[plain, 0, 0, 4, 0]);
    me.ask("file unlock", "UnlockFile", &[plain, 0, 0, 4, 0]);
    let ov = me.overlapped(OV, 0, 0);
    let text = me.text("abcd");
    me.ask("file write overlapped", "WriteFile", &[plain, text, 4, n, ov]);
    me.ask("file write overlapped result", "GetOverlappedResult", &[plain, ov, n, 0]);
    let ov = me.overlapped(OV, 0, 0);
    me.ask("file read overlapped", "ReadFile", &[plain, buffer, 4, n, ov]);
    me.ask("file read overlapped result", "GetOverlappedResult", &[plain, ov, n, 1]);
    me.ask("file cancel", "CancelIo", &[plain]);
    me.ask("file cancel ex", "CancelIoEx", &[plain, 0]);
    me.ask("file duplicate", "DuplicateHandle", &[u64::MAX, plain, u64::MAX, u64::from(OUT), 0, 0, 2]);
    let copy = u64::from(me.m.read_u32(OUT).unwrap());
    me.ask("file close copy", "CloseHandle", &[copy]);
    me.ask("file close", "CloseHandle", &[plain]);
    me.ask("file delete", "DeleteFileA", &[path]);

    // A named pipe, both ends overlapped.
    let pipe = u64::from(PIPE);
    let server = u64::from(me.call("CreateNamedPipeA", &[pipe, 3 | OVERLAPPED_FLAG, 0, 1, 512, 512, 0, 0]).0);
    let ov = me.overlapped(OV, event, 0);
    me.call("ResetEvent", &[event.into()]);
    me.ask("pipe connect", "ConnectNamedPipe", &[server, ov]);
    me.ask("pipe connect result early", "GetOverlappedResult", &[server, ov, n, 0]);
    let (client, gle) = me.call("CreateFileA", &[pipe, 0xC000_0000, 0, 0, 3, OVERLAPPED_FLAG, 0]);
    writeln!(me.out, "pipe open client ret={} gle={gle}", u32::from(client != INVALID)).unwrap();
    let client = u64::from(client);
    me.ask("pipe connect result", "GetOverlappedResult", &[server, ov, n, 1]);
    let ov = me.overlapped(OV, event, 0);
    me.call("ResetEvent", &[event.into()]);
    me.ask("pipe connect again", "ConnectNamedPipe", &[server, ov]);
    let ov = me.overlapped(OV, event, 0);
    me.call("ResetEvent", &[event.into()]);
    me.ask("pipe read", "ReadFile", &[server, buffer, 8, 0, ov]);
    me.ask("pipe read result early", "GetOverlappedResult", &[server, ov, n, 0]);
    let ov2 = me.overlapped(OV2, 0, 0);
    let text = me.text("hello");
    me.ask("pipe write", "WriteFile", &[client, text, 5, n, ov2]);
    me.ask("pipe write result", "GetOverlappedResult", &[client, ov2, n, 0]);
    me.ask("pipe read wait", "WaitForSingleObject", &[event.into(), 1000]);
    me.ask("pipe read result", "GetOverlappedResult", &[server, ov, n, 0]);
    let count = me.n();
    writeln!(me.out, "pipe read result n={count}").unwrap();
    let ov2 = me.overlapped(OV2, 0, 0);
    let text = me.text("more");
    me.call("WriteFile", &[client, text, 4, n, ov2]);
    me.ask("pipe peek", "PeekNamedPipe", &[server, buffer, 8, n, 0, 0]);
    let ov = me.overlapped(OV, event, 0);
    me.ask("pipe read ready", "ReadFile", &[server, buffer, 8, n, ov]);
    me.ask("pipe read ready result", "GetOverlappedResult", &[server, ov, n, 0]);
    me.ask("pipe peek empty", "PeekNamedPipe", &[server, buffer, 8, n, 0, 0]);
    // A read under way, cancelled.
    let ov = me.overlapped(OV, event, 0);
    me.call("ResetEvent", &[event.into()]);
    me.call("ReadFile", &[server, buffer, 8, 0, ov]);
    me.ask("pipe cancel ex", "CancelIoEx", &[server, ov]);
    me.ask("pipe cancelled result", "GetOverlappedResult", &[server, ov, n, 1]);
    me.ask("pipe cancel ex none", "CancelIoEx", &[server, ov]);
    me.call("ReadFile", &[server, buffer, 8, 0, ov]);
    me.ask("pipe cancel", "CancelIo", &[server]);
    me.ask("pipe cancelled result again", "GetOverlappedResult", &[server, ov, n, 1]);
    me.m.write_u32(N, 0).unwrap();
    me.ask("pipe set state", "SetNamedPipeHandleState", &[client, n, 0, 0]);
    me.ask("pipe info", "GetNamedPipeInfo", &[server, n, 0, 0, 0]);
    me.ask("pipe flush", "FlushFileBuffers", &[server]);
    me.ask("pipe disconnect", "DisconnectNamedPipe", &[server]);
    me.ask("pipe close client", "CloseHandle", &[client]);
    me.ask("pipe close server", "CloseHandle", &[server]);

    // A completion port.
    let (port, gle) = me.call("CreateIoCompletionPort", &[u64::MAX, 0, 0, 1]);
    writeln!(me.out, "port create ret={} gle={gle}", u32::from(port != 0)).unwrap();
    let port = u64::from(port);
    let (key, got) = (u64::from(OUT), u64::from(OUT + 8));
    me.ask("port post", "PostQueuedCompletionStatus", &[port, 5, 7, 0]);
    me.ask("port get", "GetQueuedCompletionStatus", &[port, n, key, got, 0]);
    me.ask("port get none", "GetQueuedCompletionStatus", &[port, n, key, got, 0]);
    me.call("PostQueuedCompletionStatus", &[port, 5, 7, 0]);
    me.ask("port get ex", "GetQueuedCompletionStatusEx", &[port, u64::from(ENTRIES), 2, n, 0, 0]);
    me.ask("port get ex none", "GetQueuedCompletionStatusEx", &[port, u64::from(ENTRIES), 2, n, 0, 0]);
    me.ask("port close", "CloseHandle", &[port]);

    // Events and waits.
    let event = u64::from(event);
    me.ask("event set", "SetEvent", &[event]);
    me.ask("event wait", "WaitForSingleObject", &[event, 0]);
    me.ask("event reset", "ResetEvent", &[event]);
    me.ask("event wait timeout", "WaitForSingleObject", &[event, 0]);
    me.m.write_ptr(OUT, event).unwrap();
    me.ask("event wait many timeout", "WaitForMultipleObjects", &[1, u64::from(OUT), 0, 0]);
    me.ask("event close", "CloseHandle", &[event]);
}

fn replay(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "ovgle2336-64" } else { "ovgle2336-32" });
    let mut me = Process::new(x64);
    ovgle2336(&mut me);
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#') && !NEEDS_A_CPU.iter().any(|label| line.starts_with(label))).collect();
    let mut wrong = Vec::new();
    for (otw, windows) in me.out.lines().zip(&windows) {
        if otw != *windows {
            wrong.push(format!("{otw} (Windows: {windows})"));
        }
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(me.out.lines().count(), windows.len());
}

#[test]
fn last_errors_in_a_32_bit_process_as_on_windows() {
    replay(false);
}

#[test]
fn last_errors_in_a_64_bit_process_as_on_windows() {
    replay(true);
}
