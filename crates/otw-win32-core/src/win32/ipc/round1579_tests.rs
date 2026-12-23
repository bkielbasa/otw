//! Round x1579 of `pipe1518.c` (#1544, #1584), replayed line for line:
//! the OVERLAPPED_ENTRY GetQueuedCompletionStatusEx gives for a pipe's
//! operations and for PostQueuedCompletionStatus packets (`x-port-*`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// `pipe1518.exe x1579`'s output on Windows Server 2025, 64-bit (the
/// lines replayed here were the same on 2022 and in 32-bit processes).
const X1579: &str = include_str!("../testdata/pipe1518-x1579-windows.txt");

const OV1: u64 = 0x3200;
const OV2: u64 = 0x3300;
const ENTRIES: u64 = 0x3400;
const OVERLAPPED_FLAG: u64 = 0x4000_0000;

/// C's `%#lx`: 0 has no prefix.
fn hex(value: u64) -> String {
    let value = value as u32;
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

impl Me {
    fn x_ov(&mut self, at: u64) {
        self.m.write_bytes(at as u32, &[0; 32]).unwrap();
    }

    fn x_fields(&mut self, at: u64) -> (u64, u64) {
        let ptr = self.ptr();
        (self.m.read_ptr(at as u32).unwrap(), self.m.read_ptr(at as u32 + ptr).unwrap())
    }

    fn x_rd(&mut self, label: &str, h: u64, len: u64, at: u64) {
        let (ret, gle) = self.checked("ReadFile", &[h, BUF, len, 0, at], false);
        let (internal, high) = self.x_fields(at);
        self.lines.push(Self::res(label, ret, gle) + &format!(" internal={} high={}", hex(internal), high as u32));
    }

    fn x_call(&mut self, label: &str, name: &str, args: &[u64]) {
        let (ret, gle) = self.checked(name, args, false);
        self.lines.push(Self::res(label, ret, gle));
    }

    /// The probe's x_entries: GetQueuedCompletionStatusEx of up to four.
    fn x_entries(&mut self, label: &str, port: u64, one: u64, two: u64, timeout: u64) {
        let ptr = u64::from(self.ptr());
        self.m.write_bytes(ENTRIES as u32, &[0xcc; 128]).unwrap();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("GetQueuedCompletionStatusEx", &[port, ENTRIES, 4, N, timeout, 0], false);
        let n = if ret != 0 { self.u32_at(N) } else { 0 };
        let mut line = Self::res(label, ret, gle) + &format!(" count={n}");
        for i in 0..u64::from(n.min(4)) {
            let at = (ENTRIES + i * 4 * ptr) as u32;
            let key = self.m.read_ptr(at).unwrap();
            let ov = self.m.read_ptr(at + ptr as u32).unwrap();
            let internal = self.m.read_ptr(at + 2 * ptr as u32).unwrap();
            let bytes = self.m.read_u32(at + 3 * ptr as u32).unwrap();
            let which = if ov == one { "one" } else if two != 0 && ov == two { "two" } else if ov != 0 { "other" } else { "null" };
            line += &format!(" [key={} ov={which} internal={} bytes={bytes}", key as u32, hex(internal));
            if ov != 0 {
                let (internal, high) = self.x_fields(ov);
                line += &format!(" ov.internal={} ov.high={}", hex(internal), high as u32);
            }
            line += "]";
        }
        self.lines.push(line);
    }

    fn x_write(&mut self, h: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF as u32 + 0x400, bytes).unwrap();
        self.call("WriteFile", &[h, BUF + 0x400, bytes.len() as u64, N, 0]);
    }

    /// The probe's x_ports, but the file's lines (`eof1191.c`'s, #1238).
    fn x_ports(&mut self) {
        self.name();
        let s = self.server(OVERLAPPED_FLAG, MSG, 4, 512);
        let port = self.call("CreateIoCompletionPort", &[s, 0, 5, 0]);
        self.x_ov(OV1);
        self.x_call("x-port-connect-call", "ConnectNamedPipe", &[s, OV1]);
        let c = self.open("x-port-open", 0);
        self.x_entries("x-port-connect", port, OV1, 0, 1000);
        self.x_write(c, b"0123456789");
        self.x_ov(OV1);
        self.x_rd("x-port-more-read", s, 4, OV1);
        self.x_entries("x-port-more", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-rest-read", s, 64, OV1);
        self.x_entries("x-port-rest", port, OV1, 0, 1000);
        self.x_write(c, b"abcdef");
        self.x_write(c, b"xy");
        self.x_ov(OV1);
        self.x_rd("x-port-two-a-read", s, 3, OV1);
        self.x_ov(OV2);
        self.x_rd("x-port-two-b-read", s, 64, OV2);
        self.x_entries("x-port-two", port, OV1, OV2, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-two-c-read", s, 64, OV1);
        self.x_entries("x-port-two-c", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-pend-read", s, 64, OV1);
        self.x_write(c, b"late");
        self.x_entries("x-port-pend", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.m.write_bytes(BUF as u32 + 0x400, b"back").unwrap();
        self.x_call("x-port-write-call", "WriteFile", &[s, BUF + 0x400, 4, 0, OV1]);
        self.x_entries("x-port-write", port, OV1, 0, 1000);
        self.call("ReadFile", &[c, BUF, 64, N, 0]);
        self.x_ov(OV1);
        self.x_rd("x-port-cancel-read", s, 64, OV1);
        self.call("CancelIoEx", &[s, OV1]);
        self.x_entries("x-port-cancel", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-broken-read", s, 64, OV1);
        self.close(&[c]);
        self.x_entries("x-port-broken", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-after-read", s, 64, OV1);
        // (A timeout of its own: nothing comes.)
        self.x_entries("x-port-after", port, OV1, 0, 50);
        self.call("DisconnectNamedPipe", &[s]);
        self.x_ov(OV1);
        self.x_call("x-port-reconnect-call", "ConnectNamedPipe", &[s, OV1]);
        let c = self.open("x-port-reopen", 0);
        self.x_entries("x-port-reconnect", port, OV1, 0, 1000);
        self.x_ov(OV1);
        self.x_rd("x-port-disc-read", s, 64, OV1);
        self.x_call("x-port-disc", "DisconnectNamedPipe", &[s]);
        self.x_entries("x-port-disc", port, OV1, 0, 1000);
        self.close(&[c]);
        self.x_ov(OV1);
        let ptr = self.ptr();
        self.m.write_ptr(OV1 as u32, 0x1111).unwrap();
        self.m.write_ptr(OV1 as u32 + ptr, 0x2222).unwrap();
        self.x_call("x-port-post-call", "PostQueuedCompletionStatus", &[port, 7, 9, OV1]);
        self.x_entries("x-port-post", port, OV1, 0, 1000);
        self.call("PostQueuedCompletionStatus", &[port, 0, 0, 0]);
        self.x_entries("x-port-post-null", port, OV1, 0, 1000);
        self.close(&[s, port]);
    }
}

/// Windows' lines of `prefix`, but those of `but`.
fn windows(prefix: &str, but: &str) -> Vec<String> {
    X1579.lines().filter(|l| l.starts_with(prefix) && (but.is_empty() || !l.starts_with(but))).map(String::from).collect()
}

fn ports(wide: bool) {
    let mut me = Me::new(wide);
    me.x_ports();
    assert_eq!(me.lines, windows("x-port-", "x-port-file"), "{} bits", me.ptr() * 8);
}

/// A pipe's packets give the operation's NTSTATUS in the entry's Internal
/// (STATUS_BUFFER_OVERFLOW, STATUS_CANCELLED, STATUS_PIPE_BROKEN,
/// STATUS_PIPE_DISCONNECTED, 0), a posted packet 0 whatever its OVERLAPPED
/// holds (#1544).
#[test]
fn completion_entries_say_a_pipe_operations_status_32_bit() {
    ports(false);
}

#[test]
fn completion_entries_say_a_pipe_operations_status_64_bit() {
    ports(true);
}

/// The probe's x_start of a WaitNamedPipe: on another thread of the
/// process; back once it waits.
struct Wait {
    pid: u32,
    thread: u32,
    rx: ::std::sync::mpsc::Receiver<(u64, u32)>,
}

impl Wait {
    fn waits(&self) -> bool {
        wait_named::is_waiting(self.pid, self.thread)
    }

    /// The probe's x_end: `ended=1 ret= gle= n=` (n untouched).
    fn end(&self, label: &str) -> String {
        let (ret, gle) = self.rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the wait returns");
        format!("{label} ended=1 ret={} gle={gle} n={DEAD}", u32::from(ret != 0))
    }
}

impl Me {
    fn x_wait(&mut self, ms: u32) -> Wait {
        let (pid, wide) = (self.ctx.shared.borrow().pid, self.wide);
        let thread = crate::win32::tid::next_id();
        let name = self.m.read_bytes(NAME as u32, 128).unwrap();
        let (tx, rx) = ::std::sync::mpsc::channel();
        ::std::thread::spawn(move || {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = wide;
            ctx.shared.borrow_mut().pid = pid;
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let mut m = ThreadMemory { memory: Sparse::new(if wide { 8 } else { 4 }), thread, stop };
            m.write_bytes(NAME as u32, &name).unwrap();
            ctx.shared.borrow_mut().last_error = DEAD;
            // (A 64-bit thread's last error is in its TEB.)
            let teb = m.current_tib();
            m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, DEAD).unwrap();
            let args = [NAME, u64::from(ms)];
            let args = if wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
            let outcome = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &crate::win32::ImportName::ByName("WaitNamedPipeA".into()), &args, 0).expect("WaitNamedPipeA");
            let _ = tx.send((u64::from(outcome.value), ctx.shared.borrow().last_error));
        });
        let wait = Wait { pid, thread, rx };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !wait.waits() {
            assert!(std::time::Instant::now() < deadline, "the wait neither waits nor returned");
            ::std::thread::sleep(std::time::Duration::from_millis(1));
        }
        wait
    }

    /// The probe's x_waits.
    fn x_waits(&mut self) {
        self.name();
        let s = self.server(0, 0, 4, 512);
        let c = self.open("x-wait-open", 0);
        // (The probe's 5000 ms limit made longer than any real wait: a
        // limit all the same, never out before the cancel, #1733.)
        for (label, ms) in [("x-wait-forever-csi", u32::MAX), ("x-wait-5000-csi", 600_000)] {
            let wait = self.x_wait(ms);
            self.lines.push(format!("{label}-waits waits={}", u32::from(wait.waits())));
            self.csi(label, wait.thread);
            let end = wait.end(&format!("{label}-end"));
            self.lines.push(end);
        }
        let wait = self.x_wait(u32::MAX);
        self.one("x-wait-forever-cixserver", "CancelIoEx", &[s, 0], false);
        self.one("x-wait-forever-cixclient", "CancelIoEx", &[c, 0], false);
        // (Windows waited a second: still waiting.)
        let ended = if wait.waits() { 0 } else { 1 };
        self.lines.push(format!("x-wait-forever-cix-end ended={ended}"));
        let extra = self.server(0, 0, 4, 512);
        let end = wait.end("x-wait-forever-cix-end-then");
        self.lines.push(end);
        self.close(&[extra]);
        let (ret, gle) = self.checked("WaitNamedPipeA", &[NAME, 100], false);
        self.lines.push(Self::res("x-wait-after", ret, gle));
        self.close(&[c, s]);
    }
}

fn waits(wide: bool) {
    let mut me = Me::new(wide);
    me.x_waits();
    assert_eq!(me.lines, windows("x-wait-", ""), "{} bits", me.ptr() * 8);
}

/// CancelSynchronousIo of a thread in WaitNamedPipe ends it with
/// ERROR_OPERATION_ABORTED; CancelIoEx of the pipe's ends does not
/// (#1579).
#[test]
fn cancelling_a_wait_named_pipe_aborts_it_32_bit() {
    waits(false);
}

#[test]
fn cancelling_a_wait_named_pipe_aborts_it_64_bit() {
    waits(true);
}
