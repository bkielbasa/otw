//! Round d1571 of `pipe1518.c` (#1571): DisconnectNamedPipe with the
//! client still open, and CancelSynchronousIo / CancelIoEx(handle, NULL)
//! of a thread blocked in a pipe ReadFile, ConnectNamedPipe or
//! TransactNamedPipe, replayed line for line (the probe's op threads are
//! contexts of the same pid on threads of the test's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;


const O2: u64 = 0x3100;

/// A call of the probe's op_thread: on another thread of the process.
pub(super) struct Call {
    pid: u32,
    pub(super) thread: u32,
    shows_data: bool,
    done: Option<(u64, u32, u32, Vec<u8>)>,
    rx: ::std::sync::mpsc::Receiver<(u64, u32, u32, Vec<u8>)>,
}

impl Call {
    /// Whether it waits in its call (as the probe's Sleep(200) and look).
    pub(super) fn waits(&mut self) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            // (Late only if neither by the deadline: the clock is read
            // before the look, #2133.)
            let late = std::time::Instant::now() >= deadline;
            if self.done.is_none() {
                self.done = self.rx.try_recv().ok();
            }
            if self.done.is_some() {
                return false;
            }
            let (pid, thread) = (self.pid, self.thread);
            let writing = kobj::with(|k| k.pipes.values().any(|p| (0..2).any(|to| p.stalled[to].iter().any(|s| s.pid == pid && s.thread == thread && !s.cancelled && !p.stall_done(to, s)))));
            // (Queued and not let go, in one look: one whose turn came
            // goes on, #2017.)
            if writing || cancel::is_blocked(pid, thread) || turn::waits_for_turn(pid, thread, |_, _| false) {
                return true;
            }
            assert!(!late, "the call neither returned nor waits");
            ::std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub(super) fn end(&mut self) -> (u64, u32, u32, Vec<u8>) {
        self.done.take().unwrap_or_else(|| self.rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the call returns"))
    }
}

impl Me {
    /// The probe's op_start: `name` of `h` on another thread; returns once
    /// it waits in it (or returned).
    pub(super) fn op(&mut self, name: &'static str, h: u64, len: u64) -> Call {
        let (pid, wide) = (self.ctx.shared.borrow().pid, self.wide);
        let thread = crate::win32::tid::next_id();
        let (tx, rx) = ::std::sync::mpsc::channel();
        ::std::thread::spawn(move || {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = wide;
            ctx.shared.borrow_mut().pid = pid;
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let mut m = ThreadMemory { memory: Sparse::new(if wide { 8 } else { 4 }), thread, stop };
            m.write_bytes(BIG as u32, &[b'w'; 100]).unwrap();
            m.write_bytes(OUT as u32, b"tx").unwrap();
            m.write_u32(N as u32, DEAD).unwrap();
            ctx.shared.borrow_mut().last_error = DEAD;
            let args = match name {
                "ReadFile" => vec![h, BUF, len, N, 0],
                "WriteFile" => vec![h, BIG, len, N, 0],
                "TransactNamedPipe" => vec![h, OUT, 2, BUF, len, N, 0],
                _ => vec![h, 0],
            };
            let args = if wide { Args::new(args, true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
            let import = crate::win32::ImportName::ByName(name.into());
            let outcome = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &args, 0).expect(name);
            let ret = if wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) };
            let gle = ctx.shared.borrow().last_error;
            let n = m.read_u32(N as u32).unwrap();
            let data = if n != DEAD { m.read_bytes(BUF as u32, n.min(40) as usize).unwrap_or_default() } else { Vec::new() };
            let _ = tx.send((ret, gle, n, data));
        });
        let mut call = Call { pid, thread, shows_data: matches!(name, "ReadFile" | "TransactNamedPipe"), done: None, rx };
        call.waits();
        call
    }

    pub(super) fn op_end(&mut self, label: &str, call: &mut Call) {
        let (ret, gle, n, data) = call.end();
        let mut line = format!("{label} ended=1 ret={} gle={} n={n}", u32::from(ret != 0), if ret != 0 { 0 } else { gle });
        if call.shows_data && n != DEAD {
            let text: String = data.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
            line += &format!(" data=\"{text}\"");
        }
        self.lines.push(line);
    }

    /// The probe's client(): CreateFile of the name, its line.
    pub(super) fn open(&mut self, label: &str, flags: u64) -> u64 {
        let (h, gle) = self.checked("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, flags, 0], false);
        let opened = h as u32 != u32::MAX;
        self.lines.push(Self::res(label, u64::from(opened), gle));
        h
    }

    pub(super) fn one(&mut self, label: &str, name: &str, args: &[u64], armed: bool) {
        let (ret, gle) = self.checked(name, args, armed);
        self.lines.push(Self::res(label, ret, gle));
    }

    /// CancelSynchronousIo of `call`'s thread, through a handle to it.
    pub(super) fn csi(&mut self, label: &str, thread: u32) {
        let handle = 0x7_7770;
        self.ctx.shared.borrow_mut().sync.objects.insert(handle, crate::win32::sync::Object::Thread { id: thread, exit: None });
        self.one(label, "CancelSynchronousIo", &[u64::from(handle)], false);
        self.ctx.shared.borrow_mut().sync.objects.remove(&handle);
    }

    /// ReadFile or WriteFile of `len` bytes with the OVERLAPPED at `at`.
    fn ov_at(&mut self, label: &str, name: &str, h: u64, len: u64, at: u64) {
        let event_at = at as u32 + 2 * self.ptr() + 8;
        let event = self.m.read_ptr(event_at).unwrap();
        self.m.write_bytes(at as u32, &[0; 32]).unwrap();
        self.m.write_ptr(event_at, event).unwrap();
        self.dots();
        self.m.write_bytes(BIGBUF as u32, &vec![b'o'; len as usize]).unwrap();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let buffer = if name == "ReadFile" { BUF } else { BIGBUF };
        let (ret, gle) = self.checked(name, &[h, buffer, len, N, at], false);
        let (n, internal) = (self.u32_at(N), self.m.read_ptr(at as u32).unwrap());
        self.lines.push(Self::res(label, ret, gle) + &format!(" n={n} internal={internal:#x}"));
    }

    fn ovstate_at(&mut self, label: &str, at: u64) {
        poll(&self.ctx, &mut self.m);
        let (internal, high) = (self.m.read_ptr(at as u32).unwrap(), self.m.read_ptr(at as u32 + self.ptr()).unwrap());
        let event = self.m.read_ptr(at as u32 + 2 * self.ptr() + 8).unwrap();
        let set = self.call("WaitForSingleObject", &[event, 0]) == 0;
        self.lines.push(format!("{label} internal={internal:#x} high={high} event={}", u32::from(set)));
    }

    fn gor0_at(&mut self, label: &str, h: u64, at: u64) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("GetOverlappedResult", &[h, at, N, 0], false);
        let n = self.u32_at(N);
        self.lines.push(Self::res(label, ret, gle) + &format!(" n={n}"));
    }

    pub(super) fn new_server(&mut self, open: u64, mode: u64, size: u64) -> u64 {
        self.name();
        self.server(open, mode, 4, size)
    }

    pub(super) fn anonymous_pipe(&mut self) -> (u64, u64) {
        assert_eq!(self.call("CreatePipe", &[HANDLES, HANDLES + 8, 0, 0]), 1);
        (self.m.read_ptr(HANDLES as u32).unwrap(), self.m.read_ptr(HANDLES as u32 + 8).unwrap())
    }
}

pub(super) fn round1571(me: &mut Me) {
    let (event, event2) = (me.call("CreateEventA", &[0, 1, 0, 0]), me.call("CreateEventA", &[0, 1, 0, 0]));
    for (at, event) in [(O, event), (O2, event2)] {
        me.m.write_bytes(at as u32, &[0; 32]).unwrap();
        let event_at = at as u32 + 2 * me.ptr() + 8;
        me.m.write_ptr(event_at, event).unwrap();
    }

    // Byte pipe, wait mode, data unread both ways.
    let s = me.new_server(0, 0, 512);
    let c = me.open("d-byte-open", 0);
    me.wr("d-byte-server-write", s, b"hello");
    me.wr("d-byte-client-write", c, b"abc");
    me.one("d-byte-disconnect", "DisconnectNamedPipe", &[s], false);
    me.pk("d-byte-client-peek", c, 64);
    me.rd("d-byte-client-read", c, 64);
    me.wr("d-byte-client-write-after", c, b"x");
    me.one("d-byte-client-flush", "FlushFileBuffers", &[c], true);
    me.state("d-byte-client-state", c);
    me.info("d-byte-client-info", c);
    me.pk("d-byte-server-peek", s, 64);
    me.rd("d-byte-server-read", s, 64);
    me.wr("d-byte-server-write-after", s, b"y");
    me.one("d-byte-server-flush", "FlushFileBuffers", &[s], true);
    me.one("d-byte-disconnect-again", "DisconnectNamedPipe", &[s], false);
    me.one("d-byte-wait100", "WaitNamedPipeA", &[NAME, 100], false);
    let pre = me.open("d-byte-open-before-connect", 0);
    assert_eq!(pre as u32, u32::MAX);
    let mut connect = me.op("ConnectNamedPipe", s, 0);
    let c2 = me.open("d-byte-open-while-connecting", 0);
    me.op_end("d-byte-connect", &mut connect);
    me.pk("d-byte-new-server-peek", s, 64);
    me.pk("d-byte-new-client-peek", c2, 64);
    me.wr("d-byte-new-client-write", c2, b"new");
    me.rd("d-byte-new-server-read", s, 64);
    me.wr("d-byte-new-server-write", s, b"srv");
    me.rd("d-byte-new-client-read", c2, 64);
    me.rd("d-byte-old-client-read", c, 64);
    me.wr("d-byte-old-client-write", c, b"z");
    me.pk("d-byte-old-client-peek", c, 64);
    me.one("d-byte-old-client-close", "CloseHandle", &[c], false);
    me.pk("d-byte-new-after-old-close", s, 64);
    me.wr("d-byte-new-server-write2", s, b"ok");
    me.rd("d-byte-new-client-read2", c2, 64);
    me.close(&[c2, s]);

    // The client closes after the disconnect; ConnectNamedPipe waits.
    let s = me.new_server(0, 0, 512);
    let c = me.open("d-close-open", 0);
    me.one("d-close-disconnect", "DisconnectNamedPipe", &[s], false);
    me.one("d-close-client-close", "CloseHandle", &[c], false);
    me.cn("d-close-connect", s, false);
    me.close(&[s]);

    // Message pipe.
    let s = me.new_server(0, MSG, 512);
    let c = me.open("d-msg-open", 0);
    me.mode("d-msg-client-mode", c, 2);
    me.wr("d-msg-server-write", s, b"m1");
    me.wr("d-msg-client-write", c, b"m2");
    me.one("d-msg-disconnect", "DisconnectNamedPipe", &[s], false);
    me.pk("d-msg-client-peek", c, 64);
    me.rd("d-msg-client-read", c, 64);
    me.wr("d-msg-client-write-after", c, b"x");
    me.rd("d-msg-server-read", s, 64);
    me.state("d-msg-client-state", c);
    me.close(&[c, s]);

    // A client blocked in a read, in a write; a server thread in a read.
    let s = me.new_server(0, 0, 16);
    let c = me.open("d-blocked-read-open", 0);
    let mut read = me.op("ReadFile", c, 64);
    me.one("d-blocked-read-disconnect", "DisconnectNamedPipe", &[s], false);
    me.op_end("d-blocked-read", &mut read);
    me.close(&[c, s]);
    let s = me.new_server(0, 0, 16);
    let c = me.open("d-blocked-write-open", 0);
    let mut write = me.op("WriteFile", c, 100);
    me.one("d-blocked-write-disconnect", "DisconnectNamedPipe", &[s], false);
    me.op_end("d-blocked-write", &mut write);
    me.close(&[c, s]);
    let s = me.new_server(0, 0, 16);
    let c = me.open("d-server-blocked-open", 0);
    // (The disconnect, on a third thread, waits behind the read, #1578.)
    let mut read = me.op("ReadFile", s, 64);
    let mut disconnect = me.op("DisconnectNamedPipe", s, 0);
    let waits = disconnect.waits();
    me.lines.push(format!("d-server-blocked-disconnect still-writing={}", u32::from(waits)));
    me.csi("d-server-blocked-cancel", read.thread);
    me.op_end("d-server-blocked-read", &mut read);
    me.op_end("d-server-blocked-disconnect", &mut disconnect);
    me.rd("d-server-blocked-client-read", c, 64);
    me.close(&[c, s]);

    // Overlapped operations pending on the client and on the server.
    let s = me.new_server(0x4000_0000, 0, 16);
    let c = me.open("d-ov-open", 0x4000_0000);
    me.ov_at("d-ov-client-read", "ReadFile", c, 64, O);
    me.ov_at("d-ov-client-write", "WriteFile", c, 100, O2);
    me.one("d-ov-disconnect", "DisconnectNamedPipe", &[s], false);
    me.ovstate_at("d-ov-client-read-state", O);
    me.gor0_at("d-ov-client-read-result", c, O);
    me.ovstate_at("d-ov-client-write-state", O2);
    me.gor0_at("d-ov-client-write-result", c, O2);
    me.close(&[c, s]);
    let s = me.new_server(0x4000_0000, 0, 16);
    let c = me.open("d-ovs-open", 0x4000_0000);
    me.ov_at("d-ovs-server-read", "ReadFile", s, 64, O);
    me.one("d-ovs-disconnect", "DisconnectNamedPipe", &[s], false);
    me.ovstate_at("d-ovs-server-read-state", O);
    me.gor0_at("d-ovs-server-read-result", s, O);
    me.close(&[c, s]);
    let s = me.new_server(0x4000_0000, 0, 16);
    me.cn("d-ovc-connect", s, true);
    me.one("d-ovc-disconnect", "DisconnectNamedPipe", &[s], false);
    me.ovstate_at("d-ovc-connect-state", O);
    me.gor0_at("d-ovc-connect-result", s, O);
    me.close(&[s]);

    // A server end no client came to, a client end (here none: the open
    // failed), an anonymous pipe's ends.
    let s = me.new_server(0, 0, 16);
    me.one("d-listening", "DisconnectNamedPipe", &[s], false);
    let c = me.open("d-listening-open-after", 0);
    me.one("d-client-end", "DisconnectNamedPipe", &[c], false);
    me.close(&[s]);
    let (r, w) = me.anonymous_pipe();
    me.one("d-anon-read-end", "DisconnectNamedPipe", &[r], false);
    me.one("d-anon-write-end", "DisconnectNamedPipe", &[w], false);
    me.close(&[r, w]);

    // CancelSynchronousIo of a thread blocked in a read.
    let s = me.new_server(0, 0, 512);
    let c = me.open("c-byte-open", 0);
    let mut read = me.op("ReadFile", c, 64);
    me.csi("c-byte-cancel", read.thread);
    me.op_end("c-byte-read", &mut read);
    me.wr("c-byte-server-write", s, b"after");
    me.rd("c-byte-client-read", c, 64);
    let mut read = me.op("ReadFile", s, 64);
    me.one("c-byte-cancelioex", "CancelIoEx", &[s, 0], false);
    me.op_end("c-byte-cancelioex-read", &mut read);
    me.one("c-byte-cancelioex-none", "CancelIoEx", &[c, 0], false);
    me.close(&[c, s]);
    let s = me.new_server(0, MSG, 512);
    let c = me.open("c-msg-open", 0);
    me.mode("c-msg-client-mode", c, 2);
    let mut read = me.op("ReadFile", c, 64);
    me.csi("c-msg-cancel", read.thread);
    me.op_end("c-msg-read", &mut read);
    me.wr("c-msg-server-write", s, b"msg");
    me.rd("c-msg-client-read", c, 64);
    let mut transact = me.op("TransactNamedPipe", c, 64);
    me.csi("c-transact-cancel", transact.thread);
    me.op_end("c-transact", &mut transact);
    me.pk("c-transact-server-peek", s, 64);
    me.close(&[c, s]);
    let (r, w) = me.anonymous_pipe();
    let mut read = me.op("ReadFile", r, 64);
    me.csi("c-anon-cancel", read.thread);
    me.op_end("c-anon-read", &mut read);
    me.wr("c-anon-write", w, b"anon");
    me.rd("c-anon-read-after", r, 64);
    me.close(&[r, w]);

    // A thread blocked in ConnectNamedPipe.
    let s = me.new_server(0, 0, 512);
    let mut connect = me.op("ConnectNamedPipe", s, 0);
    me.csi("c-connect-cancel", connect.thread);
    me.op_end("c-connect", &mut connect);
    let c = me.open("c-connect-open-after", 0);
    me.cn("c-connect-after", s, false);
    me.close(&[c, s]);
    let s = me.new_server(0, 0, 512);
    let mut connect = me.op("ConnectNamedPipe", s, 0);
    me.one("c-connect-cancelioex", "CancelIoEx", &[s, 0], false);
    me.op_end("c-connect-cancelioex-connect", &mut connect);
    me.close(&[s]);

    // Nothing to cancel: a thread in no pipe call, the calling thread.
    me.csi("c-not-in-io", crate::win32::tid::next_id());
    let current = if me.wide { 0xFFFF_FFFF_FFFF_FFFE } else { 0xFFFF_FFFE };
    me.one("c-self", "CancelSynchronousIo", &[current], false);
    me.close(&[event, event2]);
}
