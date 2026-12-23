//! Message-type named pipes (#1518): `scripts/windows-oracle/pipe1518.c`
//! replayed in a 32-bit and a 64-bit process, line for line against what
//! Windows printed, and a transaction answered by another process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

/// `pipe1518.c`'s output on Windows Server 2025 and 2022, 64-bit and
/// 32-bit (the four the same), but its exit code.
const WINDOWS: &str = include_str!("../testdata/pipe1518-windows.txt");

/// Lines not replayed: a write larger than the pipe's buffer blocks on
/// Windows until it is read (OTW's pipes take it whole at once), and the
/// transactions answered by another thread of the probe's (here
/// `a_transaction_is_answered_by_another_process`).
fn skipped(line: &str) -> bool {
    let label = line.split([' ', '=']).next().unwrap_or("");
    label.starts_with("big-thread-") || ["big-write100", "big-peek-after-blocked", "transact", "transact-short", "transact-short-rest", "call", "call-short"].contains(&label)
}

const NAME: u64 = 0x1_0000;
const BUF: u64 = 0x8000;
const OUT: u64 = 0x9000;
const O: u64 = 0x3000;
const N: u64 = 0x2800;
const N2: u64 = 0x2804;
const N3: u64 = 0x2808;
const N4: u64 = 0x280c;
const HANDLES: u64 = 0x2810;
const BIG: u64 = 0x10_0000;
const DEAD: u32 = 0xdead;
const MSG: u64 = 6;
const NOWAIT: u64 = 1;

/// The probe's memory: a blocking call made while `stop` is set gives up
/// at once with ERROR_OPERATION_ABORTED, as the probe's watchdog ends it
/// with CancelSynchronousIo after 1.5 s.
struct Probe {
    memory: Sparse,
    stop: std::cell::Cell<bool>,
}

impl GuestMemory for Probe {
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
    fn stopping(&self) -> bool {
        self.stop.get()
    }
}

struct Me {
    ctx: ApiContext,
    m: Probe,
    wide: bool,
    serial: u32,
    lines: Vec<String>,
    /// A blocking call made under the watchdog gives up at once (else it
    /// waits, for another process to answer).
    watchdog: bool,
}

impl Me {
    fn new(wide: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let mut m = Probe { memory: Sparse::new(if wide { 8 } else { 4 }), stop: std::cell::Cell::new(false) };
        m.write_bytes(BIG as u32, &[b'b'; 1000]).unwrap();
        m.write_bytes(BIG as u32 + 0x1000, &[b'q'; 70000]).unwrap();
        Self { ctx, m, wide, serial: 0, lines: Vec::new(), watchdog: true }
    }

    /// KERNEL32's `name`, as the program's import calls it.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        if self.wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) }
    }

    /// `call` after SetLastError(0xdead), as the probe's: its value and
    /// last error. `armed`: under the watchdog.
    fn checked(&mut self, name: &str, args: &[u64], armed: bool) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = DEAD;
        self.m.stop.set(armed && self.watchdog);
        let ret = self.call(name, args);
        self.m.stop.set(false);
        (ret, self.ctx.shared.borrow().last_error)
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        self.m.read_u32(at as u32).unwrap()
    }

    fn res(label: &str, ret: u64, gle: u32) -> String {
        format!("{label} ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { gle })
    }

    fn data(&mut self, at: u64, n: u32) -> String {
        let bytes = self.m.read_bytes(at as u32, n.min(40) as usize).unwrap();
        let text: String = bytes.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
        format!(" data=\"{text}\"")
    }

    fn dots(&mut self) {
        self.m.write_bytes(BUF as u32, &[b'.'; 256]).unwrap();
    }

    fn rd(&mut self, label: &str, h: u64, len: u64) {
        self.dots();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("ReadFile", &[h, BUF, len, N, 0], true);
        let n = self.u32_at(N);
        let mut line = Self::res(label, ret, gle) + &format!(" n={n}");
        if n != DEAD {
            line += &self.data(BUF, n);
        }
        self.lines.push(line);
    }

    fn wr(&mut self, label: &str, h: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF as u32 + 0x400, bytes).unwrap();
        self.wr_at(label, h, BUF + 0x400, bytes.len() as u64);
    }

    fn wr_at(&mut self, label: &str, h: u64, at: u64, len: u64) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("WriteFile", &[h, at, len, N, 0], true);
        let n = self.u32_at(N);
        self.lines.push(Self::res(label, ret, gle) + &format!(" n={n}"));
    }

    fn pk(&mut self, label: &str, h: u64, len: u64) {
        self.dots();
        for at in [N, N2, N3] {
            self.m.write_u32(at as u32, DEAD).unwrap();
        }
        let (ret, gle) = self.checked("PeekNamedPipe", &[h, if len != 0 { BUF } else { 0 }, len, N, N2, N3], false);
        let (n, avail, left) = (self.u32_at(N), self.u32_at(N2), self.u32_at(N3));
        let mut line = Self::res(label, ret, gle) + &format!(" n={n} avail={avail} left={left}");
        if n != DEAD {
            line += &self.data(BUF, n);
        }
        self.lines.push(line);
    }

    fn mode(&mut self, label: &str, h: u64, mode: u32) {
        self.m.write_u32(N4 as u32, mode).unwrap();
        let (ret, gle) = self.checked("SetNamedPipeHandleState", &[h, N4, 0, 0], false);
        self.lines.push(Self::res(label, ret, gle));
    }

    fn state(&mut self, label: &str, h: u64) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        self.m.write_u32(N2 as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("GetNamedPipeHandleStateA", &[h, N, N2, 0, 0, 0, 0], false);
        let (state, instances) = (self.u32_at(N), self.u32_at(N2));
        self.lines.push(Self::res(label, ret, gle) + &format!(" state={state:#x} instances={instances}"));
    }

    fn info(&mut self, label: &str, h: u64) {
        for at in [N, N2, N3, N4] {
            self.m.write_u32(at as u32, DEAD).unwrap();
        }
        let (ret, gle) = self.checked("GetNamedPipeInfo", &[h, N, N2, N3, N4], false);
        let (flags, out, input, max) = (self.u32_at(N), self.u32_at(N2), self.u32_at(N3), self.u32_at(N4));
        self.lines.push(Self::res(label, ret, gle) + &format!(" flags={flags:#x} out={out} in={input} max={max}"));
    }

    /// The probe's name(): a new pipe name at NAME.
    fn name(&mut self) {
        self.serial += 1;
        let name = format!("\\\\.\\pipe\\pipe1518-{}-{}-{}\0", self.ctx.shared.borrow().pid, self.ptr() * 8, self.serial);
        self.m.write_bytes(NAME as u32, name.as_bytes()).unwrap();
    }

    fn ptr(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }

    fn server(&mut self, open: u64, mode: u64, instances: u64, size: u64) -> u64 {
        let h = self.call("CreateNamedPipeA", &[NAME, 3 | open, mode, instances, size, size, 0, 0]);
        assert_ne!(h as u32, u32::MAX);
        h
    }

    fn client(&mut self, flags: u64) -> u64 {
        let h = self.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, flags, 0]);
        assert_ne!(h as u32, u32::MAX);
        h
    }

    fn pair(&mut self, open: u64, mode: u64, size: u64, flags: u64) -> (u64, u64) {
        self.name();
        let s = self.server(open, mode, 4, size);
        (s, self.client(flags))
    }

    fn close(&mut self, handles: &[u64]) {
        for &h in handles {
            self.call("CloseHandle", &[h]);
        }
    }

    fn event_at(&self) -> u32 {
        O as u32 + 2 * self.ptr() + 8
    }

    fn ovread(&mut self, label: &str, h: u64, len: u64) {
        let event = self.m.read_ptr(self.event_at()).unwrap();
        self.m.write_bytes(O as u32, &[0; 32]).unwrap();
        let at = self.event_at();
        self.m.write_ptr(at, event).unwrap();
        self.dots();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("ReadFile", &[h, BUF, len, N, O], false);
        let (n, internal) = (self.u32_at(N), self.m.read_ptr(O as u32).unwrap());
        self.lines.push(Self::res(label, ret, gle) + &format!(" n={n} internal={internal:#x}"));
    }

    fn gor(&mut self, label: &str, h: u64) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("GetOverlappedResult", &[h, O, N, 1], false);
        let (n, internal) = (self.u32_at(N), self.m.read_ptr(O as u32).unwrap());
        let event = self.m.read_ptr(self.event_at()).unwrap();
        let set = self.call("WaitForSingleObject", &[event, 0]) == 0;
        let mut line = Self::res(label, ret, gle) + &format!(" n={n} internal={internal:#x} event={}", u32::from(set));
        line += &self.data(BUF, if n == DEAD { 0 } else { n });
        self.lines.push(line);
    }

    /// GetQueuedCompletionStatus of `port`: its bytes, key and OVERLAPPED
    /// (`key`: the overlapped() section's line, else round2's packet()).
    fn packet(&mut self, label: &str, port: u64, timeout: u64, key: bool) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        self.m.write_ptr(N2 as u32 + 0x10, 0).unwrap();
        self.m.write_ptr(N2 as u32 + 0x20, 0).unwrap();
        let (ret, gle) = self.checked("GetQueuedCompletionStatus", &[port, N, N2 + 0x10, N2 + 0x20, timeout], false);
        let n = self.u32_at(N);
        let got = self.m.read_ptr(N2 as u32 + 0x20).unwrap();
        let ov = if got == O { "same" } else if got != 0 { "other" } else { "null" };
        let mut line = Self::res(label, ret, gle) + &format!(" n={n}");
        if key {
            let key = self.m.read_ptr(N2 as u32 + 0x10).unwrap();
            line += &format!(" key={key}");
        }
        self.lines.push(line + &format!(" ov={ov}"));
    }

    fn transact(&mut self, label: &str, c: u64, outlen: u64) {
        self.dots();
        self.m.write_bytes(OUT as u32, b"ping").unwrap();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("TransactNamedPipe", &[c, OUT, 4, BUF, outlen, N, 0], true);
        let n = self.u32_at(N);
        let mut line = Self::res(label, ret, gle) + &format!(" n={n}");
        if n != DEAD {
            line += &self.data(BUF, n);
        }
        self.lines.push(line);
    }
}

fn sync_messages(me: &mut Me) {
    let (s, c) = me.pair(0, MSG, 512, 0);
    me.state("msg-server-state", s);
    me.state("msg-client-state", c);
    me.info("msg-server-info", s);
    me.info("msg-client-info", c);
    me.mode("msg-client-mode", c, 2);
    me.state("msg-client-state-after", c);

    me.wr("msg-write10", c, b"0123456789");
    me.pk("msg-peek-full", s, 64);
    me.pk("msg-peek-short", s, 3);
    me.pk("msg-peek-none", s, 0);
    me.rd("msg-read4", s, 4);
    me.pk("msg-peek-partial", s, 64);
    me.pk("msg-peek-partial-short", s, 2);
    me.rd("msg-read-rest", s, 64);

    me.wr("msg-write-ab", c, b"ab");
    me.wr("msg-write-cd", c, b"cd");
    me.pk("msg-peek-two", s, 64);
    me.rd("msg-read-ab", s, 64);
    me.rd("msg-read-cd", s, 64);

    me.wr("msg-write-empty", c, b"");
    me.pk("msg-peek-empty", s, 64);
    me.wr("msg-write-x", c, b"x");
    me.pk("msg-peek-empty-x", s, 64);
    me.rd("msg-read-empty", s, 64);
    me.rd("msg-read-x", s, 64);

    me.wr("msg-write-hello", c, b"hello");
    me.rd("msg-read-zero", s, 0);
    me.pk("msg-peek-after-zero", s, 64);
    me.rd("msg-read-hello", s, 64);

    me.wr("msg-server-write", s, b"server-msg");
    me.rd("msg-client-read3", c, 3);
    me.rd("msg-client-read-rest", c, 64);

    me.rd("msg-read-nothing", s, 64);

    me.mode("msg-server-bytemode", s, 0);
    me.state("msg-server-state-byte", s);
    me.wr("msg-write-ab2", c, b"ab");
    me.wr("msg-write-cd2", c, b"cd");
    me.pk("msg-bytemode-peek", s, 64);
    me.rd("msg-bytemode-read3", s, 3);
    me.rd("msg-bytemode-read-rest", s, 64);
    me.wr("msg-write-empty2", c, b"");
    me.wr("msg-write-y", c, b"y");
    me.rd("msg-bytemode-read-empty", s, 64);
    me.mode("msg-server-msgmode", s, 2);
    me.wr("msg-write-0123", c, b"0123");
    me.rd("msg-read2-switch", s, 2);
    me.mode("msg-server-bytemode2", s, 0);
    me.wr("msg-write-zz", c, b"zz");
    me.rd("msg-bytemode-after-partial", s, 64);
    me.mode("msg-server-bad-mode", s, 4);
    me.mode("msg-server-nowait", s, 3);
    me.state("msg-server-state-nowait", s);
    me.rd("msg-nowait-read-nothing", s, 64);
    me.mode("msg-server-wait", s, 2);
    me.close(&[c, s]);
}

fn byte_pipes(me: &mut Me) {
    let (s, c) = me.pair(0, 0, 512, 0);
    me.state("byte-server-state", s);
    me.info("byte-server-info", s);
    me.info("byte-client-info", c);
    me.mode("byte-client-msgmode", c, 2);
    me.mode("byte-server-msgmode", s, 2);
    me.mode("byte-server-bytemode", s, 0);
    me.wr("byte-write-ab", c, b"ab");
    me.wr("byte-write-cd", c, b"cd");
    me.pk("byte-peek", s, 64);
    me.rd("byte-read3", s, 3);
    me.rd("byte-read-rest", s, 64);
    me.wr("byte-write-empty", c, b"");
    me.pk("byte-peek-empty", s, 64);
    me.rd("byte-read-after-empty", s, 64);
    me.close(&[c, s]);

    me.name();
    let (h, gle) = me.checked("CreateNamedPipeA", &[NAME, 3, 2, 4, 512, 512, 0, 0], false);
    let made = h as u32 != u32::MAX;
    me.lines.push(format!("byte-create-msgmode ok={} gle={}", u32::from(made), if made { 0 } else { gle }));
    if made {
        me.close(&[h]);
    }

    me.name();
    let s = me.server(0, 4, 4, 512);
    me.state("msgtype-bytemode-state", s);
    me.info("msgtype-bytemode-info", s);
    me.close(&[s]);
}

fn anonymous(me: &mut Me) {
    assert_eq!(me.call("CreatePipe", &[HANDLES, HANDLES + 8, 0, 0]), 1);
    let (r, w) = (me.m.read_ptr(HANDLES as u32).unwrap(), me.m.read_ptr(HANDLES as u32 + 8).unwrap());
    me.info("anon-read-info", r);
    me.info("anon-write-info", w);
    me.state("anon-read-state", r);
    me.state("anon-write-state", w);
    me.mode("anon-msgmode", r, 2);
    me.mode("anon-bytemode", r, 0);
    me.wr("anon-write-ab", w, b"ab");
    me.wr("anon-write-cd", w, b"cd");
    me.pk("anon-peek", r, 64);
    me.rd("anon-read", r, 64);
    me.close(&[r, w]);
}

fn closing(me: &mut Me) {
    let (s, c) = me.pair(0, MSG, 512, 0);
    me.mode("close-client-mode", c, 2);
    me.wr("close-write10", c, b"0123456789");
    me.wr("close-write-ab", c, b"ab");
    me.close(&[c]);
    me.pk("close-writer-gone-peek", s, 64);
    me.rd("close-writer-gone-read4", s, 4);
    me.rd("close-writer-gone-rest", s, 64);
    me.rd("close-writer-gone-ab", s, 64);
    me.rd("close-writer-gone-after", s, 64);
    me.close(&[s]);

    let (s, c) = me.pair(0, MSG, 512, 0);
    me.mode("close2-client-mode", c, 2);
    me.wr("close2-server-write", s, b"0123456789");
    me.rd("close2-client-read4", c, 4);
    me.close(&[c]);
    me.wr("close2-write-reader-gone", s, b"ab");
    me.pk("close2-peek-reader-gone", s, 64);
    me.close(&[s]);

    let (s, c) = me.pair(0, MSG, 512, 0);
    me.mode("close3-client-mode", c, 2);
    me.wr("close3-server-write", s, b"abcdef");
    me.close(&[s]);
    me.rd("close3-client-read2", c, 2);
    me.rd("close3-client-rest", c, 64);
    me.rd("close3-client-after", c, 64);
    me.close(&[c]);
}

fn big_writes(me: &mut Me) {
    let (s, c) = me.pair(0, MSG, 16, 0);
    me.info("big-info", s);
    me.mode("big-client-mode", c, 2);
    me.close(&[c, s]);

    let (s, c) = me.pair(0, MSG | NOWAIT, 16, 0);
    me.mode("nowait-client-mode", c, 3);
    me.wr_at("nowait-msg-write100", c, BIG, 100);
    me.pk("nowait-msg-peek", s, 64);
    me.wr_at("nowait-msg-write8", c, BIG, 8);
    me.wr_at("nowait-msg-write12", c, BIG, 12);
    me.pk("nowait-msg-peek2", s, 64);
    me.rd("nowait-msg-read", s, 64);
    me.rd("nowait-msg-read2", s, 64);
    me.rd("nowait-msg-read-nothing", s, 64);
    me.close(&[c, s]);

    let (s, c) = me.pair(0, NOWAIT, 16, 0);
    me.mode("nowait-byte-client-mode", c, 1);
    me.wr_at("nowait-byte-write100", c, BIG, 100);
    me.pk("nowait-byte-peek", s, 64);
    me.wr_at("nowait-byte-write100-again", c, BIG, 100);
    me.rd("nowait-byte-read-nothing-client", c, 64);
    me.close(&[c, s]);
}

fn overlapped(me: &mut Me) {
    let (s, c) = me.pair(0x4000_0000, MSG, 512, 0);
    let event = me.call("CreateEventA", &[0, 1, 0, 0]);
    let at = me.event_at();
    me.m.write_ptr(at, event).unwrap();
    me.wr("ov-write10", c, b"0123456789");
    me.ovread("ov-read4", s, 4);
    me.gor("ov-read4-result", s);
    me.ovread("ov-read-rest", s, 64);
    me.gor("ov-read-rest-result", s);

    me.ovread("ov-pending-read4", s, 4);
    me.wr("ov-pending-write8", c, b"abcdefgh");
    me.gor("ov-pending-result", s);
    me.ovread("ov-pending-rest", s, 64);
    me.gor("ov-pending-rest-result", s);

    me.wr("ov-write-hello", c, b"hello");
    me.ovread("ov-read-zero", s, 0);
    me.gor("ov-read-zero-result", s);
    me.ovread("ov-read-hello", s, 64);
    me.gor("ov-read-hello-result", s);

    me.wr("ov-write-empty", c, b"");
    me.ovread("ov-read-empty", s, 64);
    me.gor("ov-read-empty-result", s);

    let port = me.call("CreateIoCompletionPort", &[s, 0, 7, 0]);
    me.wr("port-write10", c, b"0123456789");
    me.ovread("port-read4", s, 4);
    me.packet("port-read4-packet", port, 1000, true);
    me.ovread("port-read-rest", s, 64);
    me.packet("port-read-rest-packet", port, 1000, true);
    me.close(&[event, c, s, port]);
}

fn transactions(me: &mut Me) {
    let (s, c) = me.pair(0, MSG, 512, 0);
    me.transact("transact-bytemode", c, 64);
    me.mode("transact-client-mode", c, 2);
    me.pk("transact-bytemode-left", s, 64);
    me.rd("transact-bytemode-drain", s, 64);
    // (transact, transact-short: another thread answers.)
    me.wr("transact-unread-write", s, b"zz");
    me.transact("transact-unread", c, 64);
    me.pk("transact-unread-server-peek", s, 64);
    me.rd("transact-unread-drain", c, 64);
    me.close(&[c, s]);

    let (s, c) = me.pair(0, MSG, 512, 0x4000_0000);
    me.m.write_u32(N4 as u32, 2).unwrap();
    me.call("SetNamedPipeHandleState", &[c, N4, 0, 0]);
    me.m.write_bytes(O as u32, &[0; 32]).unwrap();
    let event = me.call("CreateEventA", &[0, 1, 0, 0]);
    let at = me.event_at();
    me.m.write_ptr(at, event).unwrap();
    me.m.write_bytes(OUT as u32, b"ping").unwrap();
    for (label, len) in [("transact-ov", 64), ("transact-ov-short", 3)] {
        me.m.write_ptr(O as u32, 0).unwrap();
        me.call("ResetEvent", &[event]);
        me.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = me.checked("TransactNamedPipe", &[c, OUT, 4, BUF, len, N, O], false);
        let (n, internal) = (me.u32_at(N), me.m.read_ptr(O as u32).unwrap());
        me.lines.push(Me::res(label, ret, gle) + &format!(" n={n} internal={internal:#x}"));
        // (The server's read goes to another buffer than the reply's.)
        me.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = me.checked("ReadFile", &[s, OUT + 0x100, 64, N, 0], true);
        let n = me.u32_at(N);
        let line = Me::res(&format!("{label}-server-read"), ret, gle) + &format!(" n={n}") + &me.data(OUT + 0x100, n);
        me.lines.push(line);
        me.wr(&format!("{label}-server-write"), s, b"R:pong!");
        me.gor(&format!("{label}-result"), c);
    }
    me.close(&[event, c, s]);

    let (s, c) = me.pair(0, 0, 512, 0);
    me.transact("transact-bytetype", c, 64);
    me.pk("transact-bytetype-left", s, 64);
    me.close(&[c, s]);

    // (call, call-short: another thread answers.) A byte pipe.
    me.name();
    let s = me.server(0, 0, 4, 512);
    me.m.write_bytes(OUT as u32, b"q").unwrap();
    me.m.write_u32(N as u32, DEAD).unwrap();
    let (ret, gle) = me.checked("CallNamedPipeA", &[NAME, OUT, 1, BUF, 64, N, 2000], false);
    let n = me.u32_at(N);
    me.lines.push(Me::res("call-bytetype", ret, gle) + &format!(" n={n}"));
    me.close(&[s]);
}

fn round2(me: &mut Me) {
    let (s, c) = me.pair(0, MSG | NOWAIT, 0, 0);
    me.info("size0-info", s);
    me.mode("size0-client-mode", c, 3);
    me.state("size0-client-state", c);
    for (label, len) in [("size0-write1", 1), ("size0-write1000", 1000), ("size0-write5000", 5000), ("size0-write70000", 70000)] {
        me.wr_at(label, c, BIG + 0x1000, len);
    }
    me.pk("size0-peek", s, 0);
    me.wr_at("size0-server-write1", s, BIG + 0x1000, 1);
    me.wr_at("size0-server-write5000", s, BIG + 0x1000, 5000);
    me.pk("size0-client-peek", c, 0);
    me.close(&[c, s]);

    let (s, c) = me.pair(0, MSG | NOWAIT, 16, 0);
    me.mode("quota-client-mode", c, 3);
    me.wr_at("quota-msg-write16", c, BIG + 0x1000, 16);
    me.wr_at("quota-msg-write1", c, BIG + 0x1000, 1);
    me.wr_at("quota-msg-write0", c, BIG + 0x1000, 0);
    me.pk("quota-msg-peek", s, 0);
    me.close(&[c, s]);
    let (s, c) = me.pair(0, NOWAIT, 16, 0);
    me.mode("quota-byte-client-mode", c, 1);
    me.wr_at("quota-byte-write10", c, BIG + 0x1000, 10);
    me.wr_at("quota-byte-write10-again", c, BIG + 0x1000, 10);
    me.wr_at("quota-byte-write6", c, BIG + 0x1000, 6);
    me.pk("quota-byte-peek", s, 0);
    me.close(&[c, s]);

    me.name();
    let s = me.server(0, MSG, 5, 512);
    let s2 = me.server(0, MSG, 5, 256);
    let s3 = me.server(0, MSG, 5, 512);
    let c = me.client(0);
    me.state("inst3-server1", s);
    me.state("inst3-server2", s2);
    me.state("inst3-client", c);
    me.info("inst3-server2-info", s2);
    me.info("inst3-client-info", c);
    me.close(&[s3]);
    me.state("inst2-server1", s);
    me.close(&[c, s2, s]);

    for (label, size, both) in [("anon100", 100, true), ("anon100000", 100000, false)] {
        assert_eq!(me.call("CreatePipe", &[HANDLES, HANDLES + 8, 0, size]), 1);
        let (r, w) = (me.m.read_ptr(HANDLES as u32).unwrap(), me.m.read_ptr(HANDLES as u32 + 8).unwrap());
        me.info(&format!("{label}-read-info"), r);
        if both {
            me.info(&format!("{label}-write-info"), w);
        }
        me.close(&[r, w]);
    }

    let (s, c) = me.pair(0x4000_0000, MSG, 512, 0);
    let port = me.call("CreateIoCompletionPort", &[s, 0, 7, 0]);
    let event = me.call("CreateEventA", &[0, 1, 0, 0]);
    let at = me.event_at();
    me.m.write_ptr(at, event | 1).unwrap();
    me.wr("lowbit-write10", c, b"0123456789");
    me.ovread("lowbit-read4", s, 4);
    me.packet("lowbit-packet", port, 300, false);
    me.ovread("lowbit-read-rest", s, 64);
    me.packet("lowbit-rest-packet", port, 300, false);
    me.close(&[event]);
    me.m.write_ptr(at, 0).unwrap();
    me.call("SetFileCompletionNotificationModes", &[s, 1]);
    me.wr("skip-write10", c, b"0123456789");
    me.ovread("skip-read4", s, 4);
    me.packet("skip-packet", port, 300, false);
    me.ovread("skip-read-rest", s, 64);
    me.packet("skip-rest-packet", port, 300, false);
    me.close(&[c, s, port]);
}

fn replays(wide: bool) {
    let mut me = Me::new(wide);
    sync_messages(&mut me);
    byte_pipes(&mut me);
    anonymous(&mut me);
    closing(&mut me);
    big_writes(&mut me);
    overlapped(&mut me);
    transactions(&mut me);
    round2(&mut me);
    me.lines.push("end".into());
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !skipped(line)).collect();
    let ours: Vec<&str> = me.lines.iter().map(String::as_str).filter(|line| !skipped(line)).collect();
    for (ours, theirs) in ours.iter().zip(&windows) {
        assert_eq!(ours, theirs, "{} bits", me.ptr() * 8);
    }
    assert_eq!(ours.len(), windows.len(), "{} bits", me.ptr() * 8);
}

/// A 32-bit program's message pipes keep their messages as on Windows:
/// reads of one message at a time, ERROR_MORE_DATA and the rest after,
/// empty messages, peeks, read modes, PIPE_NOWAIT, overlapped reads and
/// their packets, transactions; byte and anonymous pipes byte streams.
#[test]
fn message_pipes_behave_as_on_windows_32_bit() {
    replays(false);
}

/// The same in a 64-bit process.
#[test]
fn message_pipes_behave_as_on_windows_64_bit() {
    replays(true);
}

/// TransactNamedPipe and CallNamedPipe wait for the reply another process
/// writes, as the probe's other thread does (`pipe1518.c transact`,
/// `transact-short`, `call`, `call-short`): the message written once, the
/// reply read as one message, too long a one ERROR_MORE_DATA with its
/// rest read after.
#[test]
fn a_transaction_is_answered_by_another_process() {
    let name = format!("\\\\.\\pipe\\pipe1518-echo-{}\0", crate::win32::tid::next_id());
    let (ready, ready_rx) = ::std::sync::mpsc::channel::<()>();
    let server_name = name.clone();
    // The server: another process on another thread, answering each
    // message with "R:" and it, on a new instance for each.
    let server = ::std::thread::spawn(move || {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        m.write_bytes(0x100, server_name.as_bytes()).unwrap();
        let wide = |o: Option<ApiOutcome>| o.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        for _ in 0..4 {
            let s = wide(call(&ctx, &mut m, "CreateNamedPipeA", &[0x100, 3, MSG, 4, 512, 512, 0, 0]));
            assert_ne!(s as u32, u32::MAX);
            ready.send(()).unwrap();
            assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[s, 0x200, 64, 0x300, 0])), 1);
            let n = m.read_u32(0x300).unwrap();
            let mut reply = b"R:".to_vec();
            reply.extend(m.read_bytes(0x200, n as usize).unwrap());
            m.write_bytes(0x400, &reply).unwrap();
            assert_eq!(wide(call(&ctx, &mut m, "WriteFile", &[s, 0x400, reply.len() as u64, 0x300, 0])), 1);
            // Until the client has read it and gone.
            while wide(call(&ctx, &mut m, "ReadFile", &[s, 0x200, 64, 0x300, 0])) != 0 {}
            call(&ctx, &mut m, "CloseHandle", &[s]);
        }
    });
    for wide in [false, true] {
        let mut me = Me::new(wide);
        me.watchdog = false;
        me.m.write_bytes(NAME as u32, name.as_bytes()).unwrap();
        for (label, len) in [("transact", 64), ("transact-short", 2)] {
            ready_rx.recv().unwrap();
            let c = me.client(0);
            me.mode("transact-client-mode", c, 2);
            me.transact(label, c, len);
            if len == 2 {
                me.rd("transact-short-rest", c, 64);
            }
            me.close(&[c]);
        }
        me.lines.retain(|line| !line.starts_with("transact-client-mode"));
        assert_eq!(
            me.lines,
            ["transact ret=1 gle=0 n=6 data=\"R:ping\"", "transact-short ret=0 gle=234 n=2 data=\"R:\"", "transact-short-rest ret=1 gle=0 n=4 data=\"ping\""],
            "{} bits",
            me.ptr() * 8
        );
    }
    server.join().unwrap();
}

/// CallNamedPipe opens the pipe, transacts and closes it: the reply, or
/// too long a one's start with ERROR_MORE_DATA (`pipe1518.c call`,
/// `call-short`).
#[test]
fn call_named_pipe_transacts_once_with_another_process() {
    let name = format!("\\\\.\\pipe\\pipe1518-call-{}\0", crate::win32::tid::next_id());
    let (ready, ready_rx) = ::std::sync::mpsc::channel::<()>();
    let server_name = name.clone();
    let server = ::std::thread::spawn(move || {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        m.write_bytes(0x100, server_name.as_bytes()).unwrap();
        let wide = |o: Option<ApiOutcome>| o.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
        for _ in 0..2 {
            let s = wide(call(&ctx, &mut m, "CreateNamedPipeA", &[0x100, 3, MSG, 4, 512, 512, 0, 0]));
            ready.send(()).unwrap();
            assert_eq!(wide(call(&ctx, &mut m, "ReadFile", &[s, 0x200, 64, 0x300, 0])), 1);
            m.write_bytes(0x400, b"R:q").unwrap();
            assert_eq!(wide(call(&ctx, &mut m, "WriteFile", &[s, 0x400, 3, 0x300, 0])), 1);
            while wide(call(&ctx, &mut m, "ReadFile", &[s, 0x200, 64, 0x300, 0])) != 0 {}
            call(&ctx, &mut m, "CloseHandle", &[s]);
        }
    });
    let mut me = Me::new(false);
    me.watchdog = false;
    me.m.write_bytes(NAME as u32, name.as_bytes()).unwrap();
    me.m.write_bytes(OUT as u32, b"q").unwrap();
    for (label, len) in [("call", 64), ("call-short", 2)] {
        ready_rx.recv().unwrap();
        me.dots();
        me.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = me.checked("CallNamedPipeA", &[NAME, OUT, 1, BUF, len, N, 2000], false);
        let n = me.u32_at(N);
        let line = Me::res(label, ret, gle) + &format!(" n={n}") + &me.data(BUF, n);
        me.lines.push(line);
    }
    assert_eq!(me.lines, ["call ret=1 gle=0 n=3 data=\"R:q\"", "call-short ret=0 gle=234 n=2 data=\"R:\""]);
    server.join().unwrap();
}
