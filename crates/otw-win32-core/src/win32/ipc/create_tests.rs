//! A named pipe's client that opens it too early or too late, a server
//! that asks for one instance too many and ConnectNamedPipe in each state
//! of its pipe, against what Windows answered
//! `scripts/windows-oracle/pipe2382.c` (`testdata/pipe2382-windows.txt`,
//! #2382): the probe's `inst`, `open`, `ov` and `call` sections made again
//! through the system call interface by a 64-bit process, OTW's answers
//! printed as the probe printed Windows'.
//!
//! A call the probe found waiting (`waits`, or a WaitNamedPipe that ran
//! out of time) is made here while the process ends: it must have come to
//! wait, which it then gives up at once. No test waits a time out.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/pipe2382-windows.txt");

const NAME: u64 = 0x1000;
const OTHER: u64 = 0x1400;
const EMPTY: u64 = 0x1800;
const NO_PIPE: u64 = 0x1810;
const FOLDER: u64 = 0x1840;
const BUF: u64 = 0x2000;
const COUNT: u64 = 0x2800;
const INFO: u64 = 0x2810;
const OVERLAPPED: u64 = 0x3000;
const PATH: u64 = 0x4000;
const STRING: u64 = 0x4400;
const ATTRIBUTES: u64 = 0x4500;
const IO: u64 = 0x4600;
const HANDLE: u64 = 0x4700;
const TEXT: u64 = 0x4800;

const DUPLEX: u64 = 3;
const INBOUND: u64 = 1;
const OUTBOUND: u64 = 2;
const FIRST: u64 = 0x8_0000;
const FLAG_OVERLAPPED: u64 = 0x4000_0000;
const MESSAGE: u64 = 4;
const READMODE_MESSAGE: u64 = 2;
const NOWAIT: u64 = 1;
const REJECT_REMOTE: u64 = 8;
const FOR_EVER: u64 = 0xFFFF_FFFF;
const INVALID: u64 = u64::MAX;

/// What Windows printed for `case` (the line that starts with it).
fn windows(case: &str) -> &'static str {
    let start = format!("{case}: ");
    WINDOWS.lines().find(|line| line.starts_with(start.as_str())).unwrap_or_else(|| panic!("no line for {case}"))
}

/// A thread's memory; `stop`: its process ends, a call that waits gives up.
struct Memory {
    memory: Sparse,
    thread: u32,
    stop: std::cell::Cell<bool>,
}

impl GuestMemory for Memory {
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
    fn stopping(&self) -> bool {
        self.stop.get()
    }
}

struct Process {
    ctx: ApiContext,
    m: Memory,
    pid: u32,
    serial: u32,
}

fn context(pid: u32) -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = pid;
    ctx
}

impl Process {
    fn new() -> Self {
        let pid = kobj::with(|k| k.new_pid(0, false));
        let mut m = Memory { memory: Sparse::new(8), thread: 1, stop: std::cell::Cell::new(false) };
        m.write_bytes(EMPTY as u32, b"\0").unwrap();
        m.write_bytes(NO_PIPE as u32, b"not a named pipe\0").unwrap();
        m.write_bytes(FOLDER as u32, b"\\\\.\\pipe\\\0").unwrap();
        m.write_bytes(TEXT as u32, b"abc").unwrap();
        let mut process = Self { ctx: context(pid), m, pid, serial: 0 };
        process.new_name(NAME);
        process
    }

    /// A name no pipe has yet, at `at`.
    fn new_name(&mut self, at: u64) -> String {
        self.serial += 1;
        let name = format!("otw-pipe2382-{}-{}", self.pid, self.serial);
        self.m.write_bytes(at as u32, format!("\\\\.\\pipe\\{name}\0").as_bytes()).unwrap();
        name
    }

    fn sys(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// KERNEL32's `name` after SetLastError(0xDEAD): its value and the
    /// last error (57005 when it set none).
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
        let value = self.sys("KERNEL32.dll", name, args);
        (value, self.ctx.shared.borrow().last_error)
    }

    /// `call` while the process ends: a call that waits gives up.
    fn ending(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.m.stop.set(true);
        let gave = self.call(name, args);
        self.m.stop.set(false);
        gave
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        self.m.read_u32(at as u32).unwrap()
    }

    fn close(&mut self, handle: u64) {
        assert_eq!(self.call("CloseHandle", &[handle]).0, 1);
    }

    fn server(&mut self, name: u64, open: u64, mode: u64, instances: u64) -> u64 {
        let (h, _) = self.call("CreateNamedPipeA", &[name, open, mode, instances, 1024, 1024, 0, 0]);
        assert_ne!(h, INVALID, "CreateNamedPipeA");
        h
    }

    /// The probe's client_open: CreateFileA of the name at `name`.
    fn client(&mut self, label: &str, name: u64) -> u64 {
        let (h, error) = self.call("CreateFileA", &[name, 0xC000_0000, 0, 0, 3, 0, 0]);
        assert_eq!(format!("{label}: {} error {error}", u32::from(h != INVALID)), windows(label));
        h
    }

    /// A call that succeeds or fails at once: `LABEL: value error code`
    /// (a success's last error is not compared: Windows leaves it, a
    /// call here may set 0).
    fn at_once(&mut self, label: &str, name: &str, args: &[u64]) {
        let (ok, error) = self.ending(name, args);
        let error = if ok == 1 { 0xDEAD } else { error };
        assert_eq!(format!("{label}: {ok} error {error}"), windows(label));
    }
}

// ── inst ──

impl Process {
    /// The probe's make(): CreateNamedPipeA, its line.
    #[allow(clippy::too_many_arguments)]
    fn make(&mut self, label: &str, name: u64, open: u64, mode: u64, instances: u64, out_size: u64, in_size: u64, timeout: u64) -> u64 {
        let (h, error) = self.call("CreateNamedPipeA", &[name, open, mode, instances, out_size, in_size, timeout, 0]);
        let label = format!("inst {label}");
        assert_eq!(format!("{label}: {} error {error}", u32::from(h != INVALID && h != 0)), windows(&label));
        h
    }

    /// The probe's second(): a first instance (up to 4, 1024 bytes each
    /// way) and a second one with other arguments.
    #[allow(clippy::too_many_arguments)]
    fn second(&mut self, what: &str, first_open: u64, first_mode: u64, open: u64, mode: u64, instances: u64, out_size: u64, in_size: u64, timeout: u64) {
        self.new_name(NAME);
        let (a, _) = self.call("CreateNamedPipeA", &[NAME, first_open, first_mode, 4, 1024, 1024, 100, 0]);
        assert_ne!(a, INVALID);
        let b = self.make(&format!("second {what}"), NAME, open, mode, instances, out_size, in_size, timeout);
        if b != INVALID {
            for i in 0..4 {
                self.m.write_u32(INFO as u32 + 4 * i, 0xAAAA).unwrap();
            }
            let (ok, _) = self.call("GetNamedPipeInfo", &[b, INFO, INFO + 4, INFO + 8, INFO + 12]);
            let (flags, out, inn, max) = (self.u32_at(INFO), self.u32_at(INFO + 4), self.u32_at(INFO + 8), self.u32_at(INFO + 12));
            let label = format!("inst second {what} info");
            assert_eq!(format!("{label}: {ok} flags {flags:X} out {out} in {inn} instances {max}"), windows(&label));
            self.close(b);
        }
        self.close(a);
    }
}

#[test]
fn create_named_pipe_refuses_what_windows_refuses() {
    let mut p = Process::new();
    p.make("no name", 0, DUPLEX, 0, 1, 1024, 1024, 0);
    p.make("empty name", EMPTY, DUPLEX, 0, 1, 1024, 1024, 0);
    p.make("a name that is no pipe's", NO_PIPE, DUPLEX, 0, 1, 1024, 1024, 0);
    p.make("the pipes' folder alone", FOLDER, DUPLEX, 0, 1, 1024, 1024, 0);
    p.new_name(NAME);
    p.make("no instances", NAME, DUPLEX, 0, 0, 1024, 1024, 0);
    p.new_name(NAME);
    p.make("256 instances", NAME, DUPLEX, 0, 256, 1024, 1024, 0);
    p.new_name(NAME);
    let a = p.make("255 instances", NAME, DUPLEX, 0, 255, 1024, 1024, 0);
    p.close(a);
    p.new_name(NAME);
    p.make("no access", NAME, 0, 0, 1, 1024, 1024, 0);
    p.new_name(NAME);
    let a = p.make("sizes 0", NAME, DUPLEX, 0, 1, 0, 0, 0);
    p.close(a);
}

#[test]
fn a_pipe_has_as_many_instances_as_its_first_one_allowed() {
    let mut p = Process::new();
    // One instance allowed.
    let a = p.make("one of 1", NAME, DUPLEX, 0, 1, 1024, 1024, 0);
    p.make("two of 1", NAME, DUPLEX, 0, 1, 1024, 1024, 0);
    p.make("two of 1 asking for 2", NAME, DUPLEX, 0, 2, 1024, 1024, 0);
    p.make("two of 1, inbound", NAME, INBOUND, 0, 1, 1024, 1024, 0);
    p.make("two of 1, first instance flag", NAME, DUPLEX | FIRST, 0, 1, 1024, 1024, 0);
    let client = p.client("inst one of 1 client", NAME);
    p.make("two of 1, the first connected", NAME, DUPLEX, 0, 1, 1024, 1024, 0);
    p.close(a);
    // (Its client still open.)
    let a = p.make("one of 1 again, the old client open", NAME, DUPLEX, 0, 1, 1024, 1024, 0);
    p.close(client);
    p.close(a);

    // Two allowed.
    p.new_name(NAME);
    let a = p.make("one of 2", NAME, DUPLEX, 0, 2, 1024, 1024, 0);
    let b = p.make("two of 2", NAME, DUPLEX, 0, 2, 1024, 1024, 0);
    p.make("three of 2", NAME, DUPLEX, 0, 2, 1024, 1024, 0);
    p.make("three of 2 asking for 3", NAME, DUPLEX, 0, 3, 1024, 1024, 0);
    p.close(b);
    let c = p.make("two of 2 again", NAME, DUPLEX, 0, 2, 1024, 1024, 0);
    p.close(c);
    p.close(a);
}

#[test]
fn a_second_instance_has_the_pipe_s_type_count_and_access_and_its_own_sizes() {
    let mut p = Process::new();
    p.second("the same", DUPLEX, 0, DUPLEX, 0, 4, 1024, 1024, 100);
    p.second("asking for 1", DUPLEX, 0, DUPLEX, 0, 1, 1024, 1024, 100);
    p.second("asking for 2", DUPLEX, 0, DUPLEX, 0, 2, 1024, 1024, 100);
    p.second("asking for 8", DUPLEX, 0, DUPLEX, 0, 8, 1024, 1024, 100);
    p.second("asking for 255", DUPLEX, 0, DUPLEX, 0, 255, 1024, 1024, 100);
    p.second("asking for 0", DUPLEX, 0, DUPLEX, 0, 0, 1024, 1024, 100);
    p.second("inbound of duplex", DUPLEX, 0, INBOUND, 0, 4, 1024, 1024, 100);
    p.second("outbound of duplex", DUPLEX, 0, OUTBOUND, 0, 4, 1024, 1024, 100);
    p.second("duplex of inbound", INBOUND, 0, DUPLEX, 0, 4, 1024, 1024, 100);
    p.second("outbound of inbound", INBOUND, 0, OUTBOUND, 0, 4, 1024, 1024, 100);
    p.second("message type of byte", DUPLEX, 0, DUPLEX, MESSAGE, 4, 1024, 1024, 100);
    p.second("byte type of message", DUPLEX, MESSAGE, DUPLEX, 0, 4, 1024, 1024, 100);
    p.second("message read mode of message", DUPLEX, MESSAGE, DUPLEX, MESSAGE | READMODE_MESSAGE, 4, 1024, 1024, 100);
    p.second("no wait", DUPLEX, 0, DUPLEX, NOWAIT, 4, 1024, 1024, 100);
    p.second("overlapped", DUPLEX, 0, DUPLEX | FLAG_OVERLAPPED, 0, 4, 1024, 1024, 100);
    p.second("other sizes", DUPLEX, 0, DUPLEX, 0, 4, 100, 5000, 100);
    p.second("other timeout", DUPLEX, 0, DUPLEX, 0, 4, 1024, 1024, 7000);
    p.second("first instance flag", DUPLEX, 0, DUPLEX | FIRST, 0, 4, 1024, 1024, 100);
    p.second("reject remote clients", DUPLEX, 0, DUPLEX, REJECT_REMOTE, 4, 1024, 1024, 100);
}

#[test]
fn pipe_reject_remote_clients_is_kept_by_create_named_pipe_for_both_ends_and_widths() {
    for x64 in [true, false] {
        let pid = kobj::with(|k| k.new_pid(0, false));
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().pid = pid;
        let mut m = Memory { memory: Sparse::new(if x64 { 8 } else { 4 }), thread: 1, stop: std::cell::Cell::new(false) };
        let invalid = if x64 { u64::MAX } else { u64::from(u32::MAX) };
        let call = |m: &mut Memory, name: &str, args: &[u64]| -> u64 {
            let import = ImportName::ByName(name.into());
            let outcome = SystemCalls::call(&ctx, m, "KERNEL32.dll", &import, &Args::new(args.to_vec(), x64), 0).unwrap();
            outcome.wide.unwrap_or(u64::from(outcome.value))
        };
        let flags_of = |m: &mut Memory, h: u64| -> u32 {
            m.write_u32(INFO as u32, 0xAAAA_AAAA).unwrap();
            assert_eq!(call(m, "GetNamedPipeInfo", &[h, INFO, 0, 0, 0]), 1);
            m.read_u32(INFO as u32).unwrap()
        };

        for (wide, idx_base) in [(false, 0u32), (true, 10u32)] {
            for (idx, mode, server_flags, client_flags) in [
                (1u32, 0u64, 0x1u32, 0x0u32),
                (2, MESSAGE, 0x5, 0x4),
                (3, REJECT_REMOTE, 0x9, 0x8),
                (4, MESSAGE | READMODE_MESSAGE | REJECT_REMOTE, 0xD, 0xC),
            ] {
                let raw = format!("\\\\.\\pipe\\otw-2186-{pid}-{}", idx_base + idx);
                if wide {
                    let bytes: Vec<u8> = format!("{raw}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
                    m.write_bytes(NAME as u32, &bytes).unwrap();
                } else {
                    m.write_bytes(NAME as u32, format!("{raw}\0").as_bytes()).unwrap();
                }
                let create_fn = if wide { "CreateNamedPipeW" } else { "CreateNamedPipeA" };
                let open_fn = if wide { "CreateFileW" } else { "CreateFileA" };
                let server = call(&mut m, create_fn, &[NAME, DUPLEX, mode, 2, 1024, 2048, 0, 0]);
                assert_ne!(server, invalid);
                assert_eq!(flags_of(&mut m, server), server_flags, "server wide={wide} x64={x64} mode={mode:#x}");

                // A second instance keeps the first instance's remote-client
                // setting even when opened without PIPE_REJECT_REMOTE_CLIENTS.
                let second = call(&mut m, create_fn, &[NAME, DUPLEX, mode & !REJECT_REMOTE, 2, 512, 512, 0, 0]);
                assert_ne!(second, invalid);
                assert_eq!(flags_of(&mut m, second), server_flags, "second server wide={wide} x64={x64} mode={mode:#x}");
                assert_eq!(call(&mut m, "CloseHandle", &[second]), 1);

                let client = call(&mut m, open_fn, &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]);
                assert_ne!(client, invalid);
                assert_eq!(flags_of(&mut m, client), client_flags, "client wide={wide} x64={x64} mode={mode:#x}");

                // Still kept across DisconnectNamedPipe.
                assert_eq!(call(&mut m, "DisconnectNamedPipe", &[server]), 1);
                assert_eq!(flags_of(&mut m, server), server_flags, "after disconnect wide={wide} x64={x64} mode={mode:#x}");
                assert_eq!(call(&mut m, "CloseHandle", &[client]), 1);
                assert_eq!(call(&mut m, "CloseHandle", &[server]), 1);
            }
        }
    }
}

#[test]
fn an_instance_a_program_did_not_get_takes_no_client() {
    // What hung a program: it asked for a second instance of a pipe of
    // one, to see it refused; the handle it got instead stayed open and
    // listening, the next client connected to it, and the blocking
    // ConnectNamedPipe of the pipe's own instance waited for ever.
    let mut p = Process::new();
    let server = p.server(NAME, DUPLEX, 0, 1);
    assert_eq!(p.call("CreateNamedPipeA", &[NAME, DUPLEX, 0, 1, 1024, 1024, 0, 0]), (INVALID, ERROR_PIPE_BUSY));
    assert_eq!(p.call("CreateNamedPipeA", &[NAME, INBOUND, 0, 1, 1024, 1024, 0, 0]).0, INVALID);
    let client = p.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]).0;
    assert_ne!(client, INVALID);
    // The client is the server's: its ConnectNamedPipe does not wait.
    assert_eq!(p.call("ConnectNamedPipe", &[server, 0]), (0, ERROR_PIPE_CONNECTED));
    assert_eq!(p.call("WriteFile", &[client, TEXT, 3, COUNT, 0]).0, 1);
    assert_eq!(p.call("ReadFile", &[server, BUF, 16, COUNT, 0]).0, 1);
    assert_eq!(p.m.read_bytes(BUF as u32, 3).unwrap(), b"abc");
    // And the name is free once both are closed.
    p.close(client);
    p.close(server);
    assert_eq!(p.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]), (INVALID, ERROR_FILE_NOT_FOUND));
    assert_eq!(p.call("WaitNamedPipeA", &[NAME, 0]), (0, ERROR_FILE_NOT_FOUND));
}

// ── open ──

impl Process {
    /// The probe's wait_pipe: WaitNamedPipeA of the name with its default
    /// timeout, 1 ms and none. One that answers at once prints its
    /// answer; one that waits has begun a wait (and gives it up as the
    /// process ends): with a timeout Windows ran it out
    /// (ERROR_SEM_TIMEOUT), without one it waited on.
    fn wait_pipe(&mut self, state: &str) {
        for (timeout, shown) in [(0, "default"), (1, "1 ms"), (FOR_EVER, "for ever")] {
            let label = format!("open {state} WaitNamedPipeA {shown}");
            let before = wait_named::begun();
            let (ok, error) = self.ending("WaitNamedPipeA", &[NAME, timeout]);
            let ours = if wait_named::begun() > before {
                assert_eq!(ok, 0, "{label}");
                if timeout == FOR_EVER {
                    assert_eq!(error, ERROR_OPERATION_ABORTED, "{label}: no time limit to run out");
                    "waits".to_string()
                } else {
                    "0 error 121".to_string()
                }
            } else {
                format!("{ok} error {}", if ok == 1 { 0xDEAD } else { error })
            };
            assert_eq!(format!("{label}: {ours}"), windows(&label));
        }
    }

    /// The probe's nt_opens: NtOpenFile and NtCreateFile of the pipe's
    /// name `name` as the object manager's `\??\pipe\NAME`.
    fn nt_opens(&mut self, state: &str, name: &str) {
        let path: Vec<u16> = format!("\\??\\pipe\\{name}").encode_utf16().collect();
        let bytes: Vec<u8> = path.iter().chain([0].iter()).flat_map(|u| u.to_le_bytes()).collect();
        self.m.write_bytes(PATH as u32, &bytes).unwrap();
        let length = (path.len() * 2) as u16;
        let mut string = Vec::new();
        string.extend_from_slice(&length.to_le_bytes());
        string.extend_from_slice(&(length + 2).to_le_bytes());
        string.extend_from_slice(&[0; 4]);
        string.extend_from_slice(&PATH.to_le_bytes());
        self.m.write_bytes(STRING as u32, &string).unwrap();
        let mut attributes = vec![0u8; 48];
        attributes[..4].copy_from_slice(&48u32.to_le_bytes());
        attributes[16..24].copy_from_slice(&STRING.to_le_bytes());
        attributes[24..28].copy_from_slice(&0x40u32.to_le_bytes()); // OBJ_CASE_INSENSITIVE
        self.m.write_bytes(ATTRIBUTES as u32, &attributes).unwrap();
        // GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE; FILE_SHARE_READ |
        // FILE_SHARE_WRITE; FILE_SYNCHRONOUS_IO_NONALERT; FILE_OPEN.
        let access = 0xC010_0000;
        let calls: [(&str, Vec<u64>); 2] =
            [("NtOpenFile", vec![HANDLE, access, ATTRIBUTES, IO, 3, 0x20]), ("NtCreateFile", vec![HANDLE, access, ATTRIBUTES, IO, 0, 0, 3, 1, 0x20, 0, 0])];
        for (call, args) in calls {
            self.m.write_bytes(HANDLE as u32, &0xAAAAu64.to_le_bytes()).unwrap();
            self.m.write_bytes(IO as u32, &[0x55; 16]).unwrap();
            let status = self.sys("ntdll.dll", call, &args) as u32;
            let handle = u64::from_le_bytes(self.m.read_bytes(HANDLE as u32, 8).unwrap().try_into().unwrap());
            let handle = match handle {
                0xAAAA => "untouched",
                0 => "0",
                _ => "set",
            };
            let label = format!("open {state} {call}");
            assert_eq!(format!("{label}: status {status:08X} handle {handle} information {:X}", self.u32_at(IO + 8)), windows(&label));
        }
    }

    /// The probe's connect_now: a blocking ConnectNamedPipe that answers
    /// at once.
    fn connect_now(&mut self, label: &str, server: u64) {
        self.at_once(label, "ConnectNamedPipe", &[server, 0]);
    }
}

#[test]
fn a_client_opens_a_pipe_as_on_windows_whatever_state_it_is_in() {
    let mut p = Process::new();
    let name = p.new_name(NAME);
    // No pipe of the name.
    p.client("open none CreateFileA", NAME);
    p.nt_opens("none", &name);
    p.wait_pipe("none");
    p.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
    let (ok, error) = p.ending("CallNamedPipeA", &[NAME, TEXT, 3, BUF, 16, COUNT, 200]);
    assert_eq!(format!("open none CallNamedPipeA: {ok} error {error} count {:X} bytes ''", p.u32_at(COUNT)), windows("open none CallNamedPipeA"));

    let (server, error) = p.call("CreateNamedPipeA", &[NAME, DUPLEX, 0, 1, 1024, 1024, 0, 0]);
    assert_eq!(format!("open create: {} error {error}", u32::from(server != INVALID)), windows("open create"));
    p.wait_pipe("listening");
    let client = p.client("open listening CreateFileA", NAME);

    // Its only instance has its client.
    p.wait_pipe("connected");
    p.client("open connected CreateFileA", NAME);
    p.nt_opens("connected", &name);
    p.connect_now("open connected ConnectNamedPipe", server);
    p.connect_now("open connected ConnectNamedPipe again", server);

    p.close(client);
    p.connect_now("open client closed ConnectNamedPipe", server);
    p.connect_now("open client closed ConnectNamedPipe again", server);
    p.client("open client closed CreateFileA", NAME);
    p.wait_pipe("client closed");

    p.at_once("open DisconnectNamedPipe", "DisconnectNamedPipe", &[server]);
    p.client("open disconnected CreateFileA", NAME);
    p.nt_opens("disconnected", &name);
    p.wait_pipe("disconnected");
    p.at_once("open DisconnectNamedPipe again", "DisconnectNamedPipe", &[server]);

    // A blocking ConnectNamedPipe before the client: it waits (and gives
    // up here, as the process ends).
    assert_eq!(p.ending("ConnectNamedPipe", &[server, 0]), (0, ERROR_OPERATION_ABORTED));
    assert!(windows("open reconnect ConnectNamedPipe before the client").ends_with(": waits"));
    // It listens from then on.
    p.wait_pipe("reconnecting");
    let client = p.client("open reconnecting CreateFileA", NAME);
    p.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
    let (ok, _) = p.call("WriteFile", &[client, TEXT, 3, COUNT, 0]);
    assert_eq!(format!("open reconnected client WriteFile: {ok} error 57005 count {:X}", p.u32_at(COUNT)), windows("open reconnected client WriteFile"));
    p.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
    let (ok, _) = p.call("ReadFile", &[server, BUF, 15, COUNT, 0]);
    let read = String::from_utf8(p.m.read_bytes(BUF as u32, 3).unwrap()).unwrap();
    assert_eq!(format!("open reconnected server ReadFile: {ok} error 57005 count {:X} bytes '{read}'", p.u32_at(COUNT)), windows("open reconnected server ReadFile"));
    p.connect_now("open reconnected ConnectNamedPipe", server);

    // The client came before a ConnectNamedPipe (another name).
    p.new_name(OTHER);
    let second = p.server(OTHER, DUPLEX, 0, 1);
    let early = p.client("open early client CreateFileA", OTHER);
    p.connect_now("open early client ConnectNamedPipe", second);
    p.close(early);
    p.close(second);
    p.client("open both closed CreateFileA", OTHER);

    // The server closes; its client stays.
    p.close(server);
    p.client("open server closed CreateFileA", NAME);
    p.nt_opens("server closed", &name);
    p.wait_pipe("server closed");
    for (call, at, label) in [("ReadFile", BUF, "open server closed client ReadFile"), ("WriteFile", TEXT, "open server closed client WriteFile")] {
        p.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
        let (ok, error) = p.ending(call, &[client, at, 3, COUNT, 0]);
        assert_eq!(format!("{label}: {ok} error {error} count {:X}", p.u32_at(COUNT)), windows(label));
    }
    p.close(client);
    let (server, error) = p.call("CreateNamedPipeA", &[NAME, DUPLEX, 0, 1, 1024, 1024, 0, 0]);
    assert_eq!(format!("open create again: {} error {error}", u32::from(server != INVALID)), windows("open create again"));
}

#[test]
fn a_blocking_connect_named_pipe_comes_back_with_the_client() {
    // `open reconnect ConnectNamedPipe`: the call that waited is TRUE
    // once a client opened the pipe (a new call would be
    // ERROR_PIPE_CONNECTED). The waiting call is a second thread of the
    // process; the client comes once it waits.
    let mut p = Process::new();
    let server = p.server(NAME, DUPLEX, 0, 1);
    let (pid, thread) = (p.pid, crate::win32::tid::next_id());
    let (tx, rx) = ::std::sync::mpsc::channel();
    let waiting = ::std::thread::spawn(move || {
        let ctx = context(pid);
        let mut m = Memory { memory: Sparse::new(8), thread, stop: std::cell::Cell::new(false) };
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        let import = ImportName::ByName("ConnectNamedPipe".into());
        let outcome = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &Args::new(vec![server, 0], true), 0).unwrap();
        let error = ctx.shared.borrow().last_error;
        let _ = tx.send((outcome.wide.unwrap_or(u64::from(outcome.value)), error));
    });
    while !cancel::is_blocked(pid, thread) {
        assert!(rx.try_recv().is_err(), "it came back before a client");
        ::std::thread::yield_now();
    }
    let client = p.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]).0;
    assert_ne!(client, INVALID);
    let (ok, error) = rx.recv().unwrap();
    waiting.join().unwrap();
    let error = if ok == 1 { 0xDEAD } else { error };
    assert_eq!(format!("open reconnect ConnectNamedPipe: {ok} error {error}"), windows("open reconnect ConnectNamedPipe"));
    assert_eq!(p.call("ConnectNamedPipe", &[server, 0]), (0, ERROR_PIPE_CONNECTED));
}

// ── ov ──

impl Process {
    fn event_set(&mut self, event: u64) -> u32 {
        u32::from(self.call("WaitForSingleObject", &[event, 0]).0 == 0)
    }

    fn internal(&mut self) -> u32 {
        self.u32_at(OVERLAPPED)
    }

    /// GetOverlappedResult without waiting: its value, error and count.
    fn result(&mut self, server: u64) -> String {
        self.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
        let (ok, error) = self.call("GetOverlappedResult", &[server, OVERLAPPED, COUNT, 0]);
        // (A success's last error: not compared.)
        let error = if ok == 1 { 0 } else { error };
        format!("{ok} error {error} count {:X}", self.u32_at(COUNT))
    }

    /// The probe's ov_connect: ConnectNamedPipe with the OVERLAPPED, its
    /// event set or not before, and GetOverlappedResult after.
    fn ov_connect(&mut self, label: &str, server: u64, event: u64, set_before: bool) {
        assert_eq!(self.call(if set_before { "SetEvent" } else { "ResetEvent" }, &[event]).0, 1);
        let mut overlapped = vec![0u8; 32];
        overlapped[..8].copy_from_slice(&0x5555u64.to_le_bytes());
        overlapped[8..16].copy_from_slice(&0x5555u64.to_le_bytes());
        overlapped[24..].copy_from_slice(&event.to_le_bytes());
        self.m.write_bytes(OVERLAPPED as u32, &overlapped).unwrap();
        let (ok, error) = self.call("ConnectNamedPipe", &[server, OVERLAPPED]);
        let line = format!("{label}: {ok} error {error} event {} (was {}) internal {:X}", self.event_set(event), u32::from(set_before), self.internal());
        assert_eq!(line, windows(label));
        let label = format!("{label} GetOverlappedResult");
        assert_eq!(format!("{label}: {}", self.result(server)), windows(&label));
    }

    /// The probe's ov_result: the event, GetOverlappedResult and the
    /// OVERLAPPED once what was under way is over (the process's pending
    /// operations looked at, as its next wait would).
    fn ov_result(&mut self, label: &str, server: u64, event: u64) {
        poll(&self.ctx, &mut self.m);
        let set = self.event_set(event);
        let result = self.result(server);
        assert_eq!(format!("{label}: event {set}, GetOverlappedResult {result} internal {:X}", self.internal()), windows(label));
    }
}

#[test]
fn an_overlapped_connect_named_pipe_answers_as_windows_does() {
    let mut p = Process::new();
    let event = p.call("CreateEventA", &[0, 1, 0, 0]).0;
    let (server, error) = p.call("CreateNamedPipeA", &[NAME, DUPLEX | FLAG_OVERLAPPED, 0, 1, 1024, 1024, 0, 0]);
    assert_eq!(format!("ov create: {} error {error}", u32::from(server != INVALID)), windows("ov create"));

    // Nobody there: pending; the event it was given set is reset.
    p.ov_connect("ov listening ConnectNamedPipe", server, event, true);
    let client = p.client("ov listening CreateFileA", NAME);
    p.ov_result("ov listening then the client", server, event);

    p.ov_connect("ov connected ConnectNamedPipe", server, event, false);
    p.ov_connect("ov connected ConnectNamedPipe event set", server, event, true);
    p.close(client);
    p.ov_connect("ov client closed ConnectNamedPipe", server, event, false);
    p.at_once("ov DisconnectNamedPipe", "DisconnectNamedPipe", &[server]);

    // Pending again, then cancelled: it listens on.
    p.ov_connect("ov disconnected ConnectNamedPipe", server, event, false);
    p.at_once("ov CancelIo", "CancelIo", &[server]);
    p.ov_result("ov cancelled", server, event);
    p.client("ov cancelled CreateFileA", NAME);

    // That client is connected: no second one, nothing under way.
    p.ov_connect("ov again ConnectNamedPipe", server, event, false);
    p.client("ov again CreateFileA", NAME);
    p.ov_result("ov again then the client", server, event);
    assert_eq!(p.call("DisconnectNamedPipe", &[server]).0, 1);
    p.client("ov not listening CreateFileA", NAME);

    // Pending, and the server end closes.
    p.ov_connect("ov last ConnectNamedPipe", server, event, false);
    p.close(server);
    poll(&p.ctx, &mut p.m);
    let line = format!("ov closed while pending: event {} internal {:X}", p.event_set(event), p.internal());
    assert_eq!(line, windows("ov closed while pending"));

    // An early client, then the overlapped ConnectNamedPipe.
    p.new_name(NAME);
    let server = p.server(NAME, DUPLEX | FLAG_OVERLAPPED, 0, 1);
    p.client("ov early client CreateFileA", NAME);
    p.ov_connect("ov early client ConnectNamedPipe", server, event, false);
    p.ov_connect("ov early client ConnectNamedPipe event set", server, event, true);
}

// ── call ──

#[test]
fn call_named_pipe_and_transact_named_pipe_refuse_what_windows_refuses() {
    let mut p = Process::new();
    // A message pipe: a client in byte read mode does not transact; with
    // the only instance taken, CallNamedPipe finds the pipe busy (its
    // wait given up here as the process ends: Windows waited its 200 ms).
    let server = p.server(NAME, DUPLEX, MESSAGE | READMODE_MESSAGE, 1);
    let client = p.client("call transact client", NAME);
    for (label, call, args) in [
        ("call transact, byte read mode", "TransactNamedPipe", vec![client, TEXT, 3, BUF, 16, COUNT, 0]),
        ("call busy CallNamedPipeA", "CallNamedPipeA", vec![NAME, TEXT, 3, BUF, 16, COUNT, 200]),
    ] {
        p.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
        let (ok, error) = p.ending(call, &args);
        assert_eq!(format!("{label}: {ok} error {error} count {:X} bytes ''", p.u32_at(COUNT)), windows(label));
    }
    p.close(client);
    p.close(server);

    // A byte pipe: CallNamedPipe cannot set its message read mode.
    p.new_name(NAME);
    let server = p.server(NAME, DUPLEX, 0, 1);
    p.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
    let (ok, error) = p.ending("CallNamedPipeA", &[NAME, TEXT, 3, BUF, 16, COUNT, 200]);
    assert_eq!(format!("call byte CallNamedPipeA: {ok} error {error} count {:X} bytes ''", p.u32_at(COUNT)), windows("call byte CallNamedPipeA"));
    // (The call's own client is gone: the instance takes the next after
    // a DisconnectNamedPipe and ConnectNamedPipe, as the probe's server
    // thread did.)
    assert_eq!(p.call("DisconnectNamedPipe", &[server]).0, 1);
    assert_eq!(p.ending("ConnectNamedPipe", &[server, 0]), (0, ERROR_OPERATION_ABORTED));
    let client = p.client("call byte transact client", NAME);
    p.m.write_u32(COUNT as u32, 0xAAAA).unwrap();
    let (ok, error) = p.ending("TransactNamedPipe", &[client, TEXT, 3, BUF, 16, COUNT, 0]);
    assert_eq!(format!("call byte transact: {ok} error {error} count {:X} bytes ''", p.u32_at(COUNT)), windows("call byte transact"));
}

// ── exits ──

#[test]
fn a_thread_waiting_in_a_pipe_call_gives_way_when_its_process_ends() {
    // `exits pipe|connect|waitpipe return|exit|terminate`: the process
    // ends with its exit code while another thread of it waits in a
    // ReadFile of a pipe, a ConnectNamedPipe or a WaitNamedPipe. Here:
    // each of those calls, made as the process ends, comes back.
    for kind in ["pipe", "connect", "waitpipe"] {
        for (how, code) in [("return", 41), ("exit", 42), ("terminate", 43)] {
            assert_eq!(windows(&format!("exits {kind} {how}")), format!("exits {kind} {how}: ended, exit code {code}"));
        }
    }
    let mut p = Process::new();
    // A connected pipe with nothing to read; its only instance taken.
    let server = p.server(NAME, DUPLEX, 0, 1);
    let client = p.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]).0;
    assert_ne!(client, INVALID);
    assert_eq!(p.ending("ReadFile", &[server, BUF, 16, COUNT, 0]).0, 0);
    assert_eq!(p.ending("WaitNamedPipeA", &[NAME, FOR_EVER]), (0, ERROR_OPERATION_ABORTED));
    // A listening one.
    p.new_name(OTHER);
    let listening = p.server(OTHER, DUPLEX, 0, 1);
    assert_eq!(p.ending("ConnectNamedPipe", &[listening, 0]), (0, ERROR_OPERATION_ABORTED));
}
