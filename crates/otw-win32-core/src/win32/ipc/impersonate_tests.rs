//! ImpersonateNamedPipeClient (#2210) replayed against what
//! `pipeimp2210.c` printed on Windows (`testdata/pipeimp2210-windows.txt`,
//! Server 2025 x64; Server 2022 and the x86 builds printed the same): the
//! same steps, printed the same way, for 64- and 32-bit processes; and the
//! MSYS2 runtime's control pipe, ended by its own process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/pipeimp2210-windows.txt");
const NAME: u32 = 0x1000;
const BUF: u32 = 0x2000;
const N: u32 = 0x2800;
const OUT: u32 = 0x2900;
const READ_WRITE: u64 = 0xC000_0000;
const DUPLEX: u64 = 3;

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn new(ptr: u32, pid: u32, name: &str) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.needs_nt = true;
            shared.pid = pid;
            shared.current_thread = crate::win32::tid::next_id();
        }
        let mut m = Sparse::new(ptr);
        m.write_bytes(NAME, format!("{name}\0").as_bytes()).unwrap();
        Self { ctx, m }
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// A pipe function: its result and the last error (57005 before it).
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let outcome = crate::win32::ipc::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.error())
    }

    fn api(&mut self, dll: &str, name: &str, args: &[u32]) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let value = crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, self.error())
    }

    fn server(&mut self, open: u64, mode: u64) -> u64 {
        self.call("CreateNamedPipeA", &[u64::from(NAME), open, mode, 2, 512, 512, 0, 0]).0
    }

    fn client(&mut self, access: u64, flags: u64) -> (u64, u32) {
        self.call("CreateFileA", &[u64::from(NAME), access, 0, 0, 3, flags, 0])
    }

    fn put(&mut self, h: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF, bytes).unwrap();
        assert_eq!(self.call("WriteFile", &[h, u64::from(BUF), bytes.len() as u64, u64::from(N), 0]).0, 1);
    }

    fn get(&mut self, h: u64, len: u64) {
        self.call("ReadFile", &[h, u64::from(BUF), len, u64::from(N), 0]);
    }

    fn close(&mut self, h: u64) {
        assert_eq!(self.call("CloseHandle", &[h]).0, 1);
    }

    /// The probe's `imp`.
    fn imp(&mut self, label: &str, h: u64) -> String {
        let (ret, gle) = self.call("ImpersonateNamedPipeClient", &[h]);
        // (GetCurrentThread(), TOKEN_QUERY, as self.)
        let (open, open_gle) = self.api("ADVAPI32.dll", "OpenThreadToken", &[-2i32 as u32, 8, 1, OUT]);
        let mut about = String::new();
        if open != 0 {
            let token = self.m.read_ptr(OUT).unwrap() as u32;
            let mut dword = |class: u32| {
                assert_eq!(self.api("ADVAPI32.dll", "GetTokenInformation", &[token, class, BUF, 4, N]).0, 1);
                self.m.read_u32(BUF).unwrap()
            };
            about = format!(" type={} level={}", dword(8), dword(9));
            self.close(u64::from(token));
        }
        let (revert, revert_gle) = self.api("ADVAPI32.dll", "RevertToSelf", &[]);
        format!("{label} impersonate={ret} gle={gle} token={open} gle={open_gle}{about} revert={revert} gle={revert_gle}")
    }

    /// The probe's `level`.
    fn level(&mut self, p: &str, mode: u64, flags: u64) -> Vec<String> {
        let s = self.server(DUPLEX, mode);
        let mut lines = vec![self.imp(&format!("{p}-no-client"), s)];
        let c = self.client(READ_WRITE, flags).0;
        lines.push(self.imp(&format!("{p}-connected"), s));
        self.put(c, b"hello");
        lines.push(self.imp(&format!("{p}-written"), s));
        self.call("PeekNamedPipe", &[s, u64::from(BUF), 2, u64::from(N), 0, 0]);
        lines.push(self.imp(&format!("{p}-peeked"), s));
        self.get(s, 2);
        lines.push(self.imp(&format!("{p}-read-part"), s));
        self.get(s, 64);
        lines.push(self.imp(&format!("{p}-read"), s));
        self.put(s, b"back");
        self.get(c, 64);
        lines.push(self.imp(&format!("{p}-client-end"), c));
        self.close(c);
        lines.push(self.imp(&format!("{p}-client-closed"), s));
        self.call("DisconnectNamedPipe", &[s]);
        lines.push(self.imp(&format!("{p}-disconnected"), s));
        lines.push(format!("{p}-next open gle={}", self.client(READ_WRITE, flags).1));
        self.close(s);
        lines
    }
}

fn name(test: &str) -> String {
    format!("\\\\.\\pipe\\imp2210-{test}-{}", crate::win32::tid::next_id())
}

#[test]
fn a_pipes_client_is_impersonated_as_on_windows() {
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| l.contains("impersonate=") || l.contains("-next open")).collect();
    for ptr in [4, 8] {
        let mut p = Process::new(ptr, crate::win32::tid::next_id(), &name("replay"));
        // PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE; SECURITY_SQOS_PRESENT
        // with each level.
        let mut got = p.level("byte", 0, 0);
        got.extend(p.level("message", 6, 0));
        for (level, label) in ["anonymous", "identification", "impersonation", "delegation"].into_iter().enumerate() {
            got.extend(p.level(label, 0, 0x10_0000 | (level as u64) << 16));
        }
        // The next client, after a disconnect (PIPE_NOWAIT listens).
        let s = p.server(DUPLEX, 0);
        let c = p.client(READ_WRITE, 0).0;
        p.put(c, b"hello");
        p.get(s, 64);
        p.call("DisconnectNamedPipe", &[s]);
        p.close(c);
        p.m.write_u32(BUF, 1).unwrap();
        p.call("SetNamedPipeHandleState", &[s, u64::from(BUF), 0, 0]);
        p.call("ConnectNamedPipe", &[s, 0]);
        got.push(p.imp("next-listening", s));
        let c = p.client(READ_WRITE, 0).0;
        got.push(p.imp("next-connected", s));
        p.put(c, b"again");
        p.get(s, 64);
        got.push(p.imp("next-read", s));
        p.close(c);
        p.close(s);
        // An anonymous pipe; handles that are no pipe's.
        p.call("CreatePipe", &[u64::from(OUT), u64::from(OUT) + 8, 0, 0]);
        let (r, w) = (p.m.read_ptr(OUT).unwrap(), p.m.read_ptr(OUT + 8).unwrap());
        p.put(w, b"hello");
        p.get(r, 64);
        got.push(p.imp("anon-read-end", r));
        got.push(p.imp("anon-write-end", w));
        p.close(r);
        p.close(w);
        let event = u64::from(p.api("KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0]).0);
        got.push(p.imp("event", event));
        assert_eq!(crate::win32::ntnative::kernel(&p.ctx, &mut p.m, "CloseHandle", &[event as u32]), 1);
        got.push(p.imp("closed", event));
        got.push(p.imp("null", 0));
        got.push(p.imp("invalid", u64::from(u32::MAX)));
        got.push(p.imp("thread", u64::from(u32::MAX - 1)));
        // One-way pipes.
        let s = p.server(1, 0);
        let c = p.client(0x4000_0000, 0).0;
        p.put(c, b"hello");
        p.get(s, 64);
        got.push(p.imp("inbound-read", s));
        p.close(c);
        p.close(s);
        let s = p.server(2, 0);
        let c = p.client(0x8000_0000, 0).0;
        p.put(s, b"hello");
        p.get(c, 64);
        got.push(p.imp("outbound-written", s));
        p.close(c);
        p.close(s);
        // (The file's lines need a file on a drive: `not_pipe_tests`.)
        let windows: Vec<&&str> = windows.iter().filter(|l| !l.starts_with("file")).collect();
        assert_eq!(got.len(), windows.len());
        for (got, windows) in got.iter().zip(windows) {
            assert_eq!(got, *windows, "{ptr}");
        }
    }
}

/// The probe's `controls`: NtFsControlFile(FSCTL_PIPE_IMPERSONATE), the
/// runtime's own ImpersonateNamedPipeClient.
#[test]
fn the_pipe_impersonation_control_code_answers_as_windows() {
    // (The file's line needs a file on a drive.)
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("ctl-") && !l.starts_with("ctl-file")).collect();
    for ptr in [4, 8] {
        let mut p = Process::new(ptr, crate::win32::tid::next_id(), &name("control"));
        let mut got = Vec::new();
        let mut ask = |p: &mut Process, label: &str, h: u64| {
            p.m.write_bytes(BUF, &[0xAA; 16]).unwrap();
            let event = p.api("KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0]).0;
            let args = [h, u64::from(event), 0, 0, u64::from(BUF), 0x11_001C, 0, 0, 0, 0];
            let status = crate::win32::nt::call(&p.ctx, &mut p.m, "NtFsControlFile", &args).unwrap().wide.unwrap();
            let token = p.api("ADVAPI32.dll", "OpenThreadToken", &[-2i32 as u32, 8, 1, OUT]).0;
            p.api("ADVAPI32.dll", "RevertToSelf", &[]);
            let set = p.api("KERNEL32.dll", "WaitForSingleObject", &[event, 0]).0;
            let (io, information) = (p.m.read_u32(BUF).unwrap(), p.m.read_u32(BUF + ptr).unwrap());
            got.push(format!("{label} fsctl=0x{status:08x} io=0x{io:08x} information=0x{information:x} event={set} token={token}"));
        };
        let s = p.server(DUPLEX, 0);
        ask(&mut p, "ctl-no-client", s);
        let c = p.client(READ_WRITE, 0).0;
        ask(&mut p, "ctl-connected", s);
        p.put(c, b"hello");
        p.get(s, 64);
        ask(&mut p, "ctl-read", s);
        ask(&mut p, "ctl-client-end", c);
        p.close(c);
        ask(&mut p, "ctl-client-closed", s);
        p.call("DisconnectNamedPipe", &[s]);
        ask(&mut p, "ctl-disconnected", s);
        p.close(s);
        let event = p.api("KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0]).0;
        ask(&mut p, "ctl-event", u64::from(event));
        ask(&mut p, "ctl-null", 0);
        assert_eq!(got, windows, "{ptr}");
    }
}

/// The probe's `session`: a thread answers requests on its process's
/// control pipe, impersonating each client, until the process itself asks
/// it to end; the asker then closes the pipe. (Two turns; before #2210 the
/// thread listened again and the close waited for ever.)
#[test]
fn a_control_pipe_ended_by_its_own_process_closes() {
    let pipe = name("session");
    let pid = crate::win32::tid::next_id();
    let mut p = Process::new(8, pid, &pipe);
    let s = p.server(DUPLEX, 6);
    let (tx, rx) = ::std::sync::mpsc::channel();
    ::std::thread::spawn(move || {
        let mut p = Process::new(8, pid, &pipe);
        let mut turns = 0;
        // (ERROR_PIPE_CONNECTED: the client was there first.)
        while let (1, _) | (0, 535) = p.call("ConnectNamedPipe", &[s, 0]) {
            turns += 1;
            p.get(s, 4);
            let request = p.m.read_u32(BUF).unwrap();
            p.call("GetNamedPipeClientProcessId", &[s, u64::from(OUT)]);
            let own = p.m.read_u32(OUT) == Some(pid);
            let known = p.call("ImpersonateNamedPipeClient", &[s]).0 == 1;
            p.api("ADVAPI32.dll", "RevertToSelf", &[]);
            p.put(s, &request.to_le_bytes());
            p.api("KERNEL32.dll", "FlushFileBuffers", &[s as u32]);
            p.call("DisconnectNamedPipe", &[s]);
            if known && own && request == 2 {
                break;
            }
        }
        let _ = tx.send(turns);
    });
    for request in [1u32, 2] {
        p.m.write_bytes(BUF, &request.to_le_bytes()).unwrap();
        // (Listening again takes the thread a moment: wait for the pipe.)
        let answer = p.call("CallNamedPipeA", &[u64::from(NAME), u64::from(BUF), 4, u64::from(OUT), 4, u64::from(N), 10_000]);
        assert_eq!((answer.0, p.m.read_u32(OUT), p.m.read_u32(N)), (1, Some(request), Some(4)), "{answer:?}");
    }
    assert_eq!(p.call("CloseHandle", &[s]).0, 1);
    assert_eq!(rx.recv_timeout(::std::time::Duration::from_secs(10)), Ok(2));
}
