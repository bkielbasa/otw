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

/// Lines not replayed here: the transactions answered by another thread
/// of the probe's (here `a_transaction_is_answered_by_another_process`).
/// (The probe's writer threads are threads of the same process here too,
/// #1542: contexts of its pid on threads of the test's.)
fn skipped(line: &str) -> bool {
    let label = line.split([' ', '=']).next().unwrap_or("");
    ["transact", "transact-short", "transact-short-rest", "call", "call-short"].contains(&label)
}

#[path = "round1571_tests.rs"]
mod round1571;
#[path = "round1577_tests.rs"]
mod round1577;
#[path = "round1579_tests.rs"]
mod round1579;
#[path = "round1582_tests.rs"]
mod round1582;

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
    me.wr_at("big-write100", c, BIG, 100);
    me.pk("big-peek-after-blocked", s, 64);
    me.close(&[c, s]);

    let (s, c) = me.pair(0, MSG, 16, 0);
    let mut w = me.writer(c, 100);
    me.lines.push(format!("big-thread-still-writing={}", u32::from(w.still())));
    me.pk("big-thread-peek", s, 8);
    me.rd("big-thread-read40", s, 40);
    me.rd("big-thread-read-rest", s, 100);
    let (ret, gle, n) = w.end();
    me.lines.push(Me::res("big-thread-write", ret, gle) + &format!(" n={n}"));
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

/// The memory of another thread of the probe's process: its own thread
/// id; `stop` ends what it is in (its thread ending, TerminateThread).
struct ThreadMemory {
    memory: Sparse,
    thread: u32,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl GuestMemory for ThreadMemory {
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
        self.stop.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// The probe's write_thread: a blocking WriteFile of `len` 'w's on
/// another thread of the same process (a context of the same pid on a
/// thread of the test's), and what it returned once it did.
struct Writer {
    pid: u32,
    thread: u32,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    done: Option<(u64, u32, u32)>,
    rx: ::std::sync::mpsc::Receiver<(u64, u32, u32)>,
}

impl Writer {
    fn poll(&mut self) {
        if self.done.is_none() {
            self.done = self.rx.try_recv().ok();
        }
    }

    /// Whether its write waits (in the pipe or to go in), as the probe's
    /// Sleep(200) and look: until it returned or waits for the reader.
    fn still(&mut self) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            // (Late only if neither by the deadline: the clock is read
            // before the look, #2133.)
            let late = std::time::Instant::now() >= deadline;
            self.poll();
            if self.done.is_some() {
                return false;
            }
            let (pid, thread) = (self.pid, self.thread);
            let waits = kobj::with(|k| k.pipes.values().any(|p| (0..2).any(|to| p.stalled[to].iter().any(|s| s.pid == pid && s.thread == thread && !s.cancelled && !p.stall_done(to, s)))));
            // (Queued and not let go, in one look: one whose turn came
            // goes on, #2017.)
            if waits || turn::waits_for_turn(pid, thread, |_, _| false) {
                return true;
            }
            assert!(!late, "the writer neither returned nor waits");
            ::std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// What WriteFile returned: its value, last error, count.
    fn end(&mut self) -> (u64, u32, u32) {
        self.poll();
        self.done.take().unwrap_or_else(|| self.rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the writer returns"))
    }

    fn stop(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        // (A thread ending wakes what it waits in.)
        kobj::notify();
    }
}

const BIGBUF: u64 = 0x40_0000;

impl Me {
    fn writer(&mut self, h: u64, len: u32) -> Writer {
        let (pid, wide) = (self.ctx.shared.borrow().pid, self.wide);
        let thread = crate::win32::tid::next_id();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = ::std::sync::mpsc::channel();
        let theirs = stop.clone();
        ::std::thread::spawn(move || {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = wide;
            ctx.shared.borrow_mut().pid = pid;
            let mut m = ThreadMemory { memory: Sparse::new(if wide { 8 } else { 4 }), thread, stop: theirs };
            m.write_bytes(BIG as u32, &vec![b'w'; len as usize]).unwrap();
            m.write_u32(N as u32, DEAD).unwrap();
            ctx.shared.borrow_mut().last_error = DEAD;
            let args = [h, BIG, u64::from(len), N, 0];
            let args = if wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
            let import = crate::win32::ImportName::ByName("WriteFile".into());
            let outcome = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &args, 0).expect("WriteFile");
            let ret = if wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) };
            let gle = ctx.shared.borrow().last_error;
            let _ = tx.send((ret, gle, m.read_u32(N as u32).unwrap()));
        });
        Writer { pid, thread, stop, done: None, rx }
    }

    fn still(&mut self, label: &str, w: &mut Writer) {
        let still = w.still();
        self.lines.push(format!("{label} still-writing={}", u32::from(still)));
    }

    fn writer_end(&mut self, label: &str, w: &mut Writer) {
        let (ret, gle, n) = w.end();
        self.lines.push(format!("{label} ended=1 ret={} gle={} n={n}", u32::from(ret != 0), if ret != 0 { 0 } else { gle }));
    }

    fn rdbig(&mut self, label: &str, h: u64, len: u64) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("ReadFile", &[h, BIGBUF, len, N, 0], true);
        let n = self.u32_at(N);
        self.lines.push(Self::res(label, ret, gle) + &format!(" n={n}"));
    }

    fn avail(&mut self, label: &str, h: u64) {
        self.m.write_u32(N2 as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("PeekNamedPipe", &[h, 0, 0, 0, N2, 0], false);
        let avail = self.u32_at(N2);
        self.lines.push(Self::res(label, ret, gle) + &format!(" avail={avail}"));
    }

    fn clear_overlapped(&mut self) {
        let event = self.m.read_ptr(self.event_at()).unwrap();
        self.m.write_bytes(O as u32, &[0; 32]).unwrap();
        let at = self.event_at();
        self.m.write_ptr(at, event).unwrap();
    }

    fn ovwrite(&mut self, label: &str, h: u64, len: u64) {
        self.clear_overlapped();
        self.m.write_bytes(BIGBUF as u32, &vec![b'o'; len as usize]).unwrap();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("WriteFile", &[h, BIGBUF, len, N, O], false);
        let (n, internal) = (self.u32_at(N), self.m.read_ptr(O as u32).unwrap());
        self.lines.push(Self::res(label, ret, gle) + &format!(" n={n} internal={internal:#x}"));
    }

    /// The OVERLAPPED after the probe's Sleep (or wait for its event):
    /// what OTW finishes when a thread of the process waits.
    fn ovstate(&mut self, label: &str) {
        poll(&self.ctx, &mut self.m);
        let (internal, high) = (self.m.read_ptr(O as u32).unwrap(), self.m.read_ptr(O as u32 + self.ptr()).unwrap());
        let event = self.m.read_ptr(self.event_at()).unwrap();
        let set = self.call("WaitForSingleObject", &[event, 0]) == 0;
        self.lines.push(format!("{label} internal={internal:#x} high={high} event={}", u32::from(set)));
    }

    fn gor0(&mut self, label: &str, h: u64) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("GetOverlappedResult", &[h, O, N, 0], false);
        let n = self.u32_at(N);
        self.lines.push(Self::res(label, ret, gle) + &format!(" n={n}"));
    }

    fn cn(&mut self, label: &str, s: u64, overlapped: bool) {
        if overlapped {
            self.clear_overlapped();
        }
        let (ret, gle) = self.checked("ConnectNamedPipe", &[s, if overlapped { O } else { 0 }], true);
        let mut line = Self::res(label, ret, gle);
        if overlapped {
            line += &format!(" internal={:#x}", self.m.read_ptr(O as u32).unwrap());
        }
        self.lines.push(line);
    }

    /// The probe's quota_steps: a writer of `len` bytes into a pipe whose
    /// reader has `quota`; reads leaving one byte too many, then enough.
    fn quota_steps(&mut self, p: &str, s: u64, c: u64, len: u32, quota: u32) {
        let mut w = self.writer(c, len);
        self.still(&format!("{p}-start"), &mut w);
        self.avail(&format!("{p}-avail"), s);
        self.rdbig(&format!("{p}-read-short"), s, u64::from(len - quota - 1));
        self.still(&format!("{p}-after-short"), &mut w);
        self.rdbig(&format!("{p}-read1"), s, 1);
        self.still(&format!("{p}-after-read1"), &mut w);
        self.rdbig(&format!("{p}-read-rest"), s, 200_000);
        self.writer_end(&format!("{p}-write"), &mut w);
    }
}

/// Round q1542 (#1542, #1543): writes larger than the room in their
/// reader's buffer, and ConnectNamedPipe of a PIPE_NOWAIT server end.
fn round1542(me: &mut Me) {
    let event = me.call("CreateEventA", &[0, 1, 0, 0]);
    let at = me.event_at();
    me.m.write_ptr(at, event).unwrap();

    let (s, c) = me.pair(0, 0, 16, 0);
    me.quota_steps("q-byte16", s, c, 100, 16);
    me.close(&[c, s]);
    let (s, c) = me.pair(0, MSG, 16, 0);
    me.mode("q-msg16-client-mode", c, 2);
    me.quota_steps("q-msg16", s, c, 100, 16);
    me.close(&[c, s]);
    let (s, c) = me.pair(0, 0, 0, 0);
    me.wr("q-size0-write0", c, b"");
    let mut w = me.writer(c, 5);
    me.still("q-size0-start", &mut w);
    me.avail("q-size0-avail", s);
    me.rdbig("q-size0-read2", s, 2);
    me.still("q-size0-after-read2", &mut w);
    me.rdbig("q-size0-read3", s, 3);
    me.still("q-size0-after-read3", &mut w);
    me.writer_end("q-size0-write", &mut w);
    me.close(&[c, s]);

    assert_eq!(me.call("CreatePipe", &[HANDLES, HANDLES + 8, 0, 0]), 1);
    let (r, wh) = (me.m.read_ptr(HANDLES as u32).unwrap(), me.m.read_ptr(HANDLES as u32 + 8).unwrap());
    me.wr_at("q-anon-write4096", wh, BIG, 4096);
    me.rdbig("q-anon-read4096", r, 200_000);
    me.wr_at("q-anon-write4097", wh, BIG, 4097);
    me.avail("q-anon-avail-after-4097", r);
    me.rdbig("q-anon-drain-4097", r, 200_000);
    me.quota_steps("q-anon10000", r, wh, 10000, 4096);
    me.wr_at("q-anon-write4000", wh, BIG, 4000);
    let mut w = me.writer(wh, 200);
    me.still("q-anon-more200-start", &mut w);
    me.avail("q-anon-more200-avail", r);
    me.rdbig("q-anon-more200-read103", r, 103);
    me.still("q-anon-more200-after-103", &mut w);
    me.rdbig("q-anon-more200-read1", r, 1);
    me.still("q-anon-more200-after-104", &mut w);
    me.rdbig("q-anon-more200-rest", r, 200_000);
    me.writer_end("q-anon-more200-write", &mut w);
    let mut w = me.writer(wh, 100_000);
    me.still("q-anon-100000-start", &mut w);
    me.avail("q-anon-100000-avail", r);
    me.rdbig("q-anon-100000-read1", r, 200_000);
    me.rdbig("q-anon-100000-read2", r, 200_000);
    me.still("q-anon-100000-after", &mut w);
    me.writer_end("q-anon-100000-write", &mut w);
    let mut w = me.writer(wh, 5000);
    assert!(w.still());
    let mut w2 = me.writer(wh, 5000);
    me.still("q-anon-two-start", &mut w2);
    me.avail("q-anon-two-avail", r);
    me.rdbig("q-anon-two-read5000", r, 5000);
    me.still("q-anon-two-after-5000-first", &mut w);
    me.still("q-anon-two-after-5000-second", &mut w2);
    me.rdbig("q-anon-two-read-rest", r, 200_000);
    me.writer_end("q-anon-two-first", &mut w);
    me.writer_end("q-anon-two-second", &mut w2);
    // CancelSynchronousIo of the writer's thread (a handle to it).
    let mut w = me.writer(wh, 10000);
    assert!(w.still());
    me.rdbig("q-anon-cancel-read3000", r, 3000);
    let thread = 0x7_7770;
    me.ctx.shared.borrow_mut().sync.objects.insert(thread, crate::win32::sync::Object::Thread { id: w.thread, exit: None });
    let (ret, gle) = me.checked("CancelSynchronousIo", &[u64::from(thread)], false);
    me.ctx.shared.borrow_mut().sync.objects.remove(&thread);
    me.lines.push(format!("q-anon-cancel ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { gle }));
    me.writer_end("q-anon-cancel-write", &mut w);
    me.avail("q-anon-cancel-avail", r);
    me.rdbig("q-anon-cancel-drain", r, 200_000);
    let mut w = me.writer(wh, 10000);
    assert!(w.still());
    let (ret, gle) = me.checked("CancelIoEx", &[wh, 0], false);
    me.lines.push(format!("q-anon-cancelioex ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { gle }));
    me.writer_end("q-anon-cancelioex-write", &mut w);
    me.avail("q-anon-cancelioex-avail", r);
    me.rdbig("q-anon-cancelioex-drain", r, 200_000);
    // TerminateThread: what it was in gives way.
    let mut w = me.writer(wh, 10000);
    assert!(w.still());
    w.stop();
    w.end();
    me.avail("q-anon-terminated-avail", r);
    me.rdbig("q-anon-terminated-drain", r, 200_000);
    let mut w = me.writer(wh, 10000);
    assert!(w.still());
    me.rdbig("q-anon-close-read100", r, 100);
    me.close(&[r]);
    me.writer_end("q-anon-close-write", &mut w);
    me.close(&[wh]);

    let (s, c) = me.pair(0, 0, 16, 0);
    let mut w = me.writer(c, 100);
    assert!(w.still());
    me.close(&[s]);
    me.writer_end("q-named-close-write", &mut w);
    me.close(&[c]);

    let (s, c) = me.pair(0x4000_0000, 0, 16, 0);
    let port = me.call("CreateIoCompletionPort", &[s, 0, 9, 0]);
    me.ovwrite("q-ov-write100", s, 100);
    me.ovstate("q-ov-write100-state");
    me.avail("q-ov-avail", c);
    me.rdbig("q-ov-read83", c, 83);
    me.ovstate("q-ov-after-83");
    me.rdbig("q-ov-read1", c, 1);
    me.ovstate("q-ov-after-84");
    me.rdbig("q-ov-read-rest", c, 200_000);
    me.packet("q-ov-packet", port, 300, true);
    me.ovwrite("q-ov-write10", s, 10);
    me.ovwrite("q-ov-write10-again", s, 10);
    me.rdbig("q-ov-read4", c, 4);
    me.ovstate("q-ov-after-read4");
    me.rdbig("q-ov-read-rest2", c, 200_000);
    loop {
        me.m.write_u32(N as u32, DEAD).unwrap();
        if me.call("GetQueuedCompletionStatus", &[port, N, N2 + 0x10, N2 + 0x20, 100]) == 0 {
            break;
        }
        let n = me.u32_at(N);
        me.lines.push(format!("q-ov-packet2 n={n}"));
    }
    me.ovwrite("q-ovc-write100", s, 100);
    let (ret, gle) = me.checked("CancelIoEx", &[s, O], false);
    me.lines.push(format!("q-ovc-cancel ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { gle }));
    me.ovstate("q-ovc-state");
    me.gor0("q-ovc-result", s);
    me.avail("q-ovc-avail", c);
    me.packet("q-ovc-packet", port, 300, false);
    me.ovwrite("q-ovr-write100", s, 100);
    me.close(&[c]);
    me.ovstate("q-ovr-state");
    me.gor0("q-ovr-result", s);
    me.close(&[s, port]);
    let (s, c) = me.pair(0x4000_0000, 0, 16, 0);
    me.ovwrite("q-ovw-write100", s, 100);
    me.close(&[s]);
    me.ovstate("q-ovw-state");
    me.avail("q-ovw-avail", c);
    me.rdbig("q-ovw-read", c, 200_000);
    // (Done once read, as Windows completes it then: not later, on the
    // OVERLAPPED the connects below use.)
    poll(&me.ctx, &mut me.m);
    me.close(&[c]);

    // ConnectNamedPipe of a PIPE_NOWAIT server end (#1543).
    me.name();
    let s = me.server(0, NOWAIT, 2, 512);
    me.cn("cn-nowait-none", s, false);
    me.cn("cn-nowait-none-again", s, false);
    me.rd("cn-nowait-none-read", s, 64);
    me.wr("cn-nowait-none-write", s, b"ab");
    me.pk("cn-nowait-none-peek", s, 64);
    let c = me.client(0);
    me.cn("cn-nowait-connected", s, false);
    me.wr("cn-nowait-client-write", c, b"xy");
    me.close(&[c]);
    me.cn("cn-nowait-closed", s, false);
    me.rd("cn-nowait-closed-read", s, 64);
    me.rd("cn-nowait-closed-read2", s, 64);
    me.cn("cn-nowait-closed-again", s, false);
    let (ret, gle) = me.checked("DisconnectNamedPipe", &[s], false);
    me.lines.push(Me::res("cn-nowait-disconnect", ret, gle));
    me.cn("cn-nowait-after-disconnect", s, false);
    me.close(&[s]);
    let s = me.server(0, 0, 2, 512);
    me.mode("cn-set-nowait", s, 1);
    me.cn("cn-set-nowait-none", s, false);
    me.mode("cn-set-wait", s, 0);
    let c = me.client(0);
    me.cn("cn-wait-connected", s, false);
    me.close(&[c]);
    me.cn("cn-wait-closed", s, false);
    me.close(&[s]);
    let s = me.server(0x4000_0000, NOWAIT, 2, 512);
    me.cn("cn-ov-nowait-none", s, true);
    let set = me.call("WaitForSingleObject", &[event, 0]) == 0;
    me.lines.push(format!("cn-ov-nowait-none-event={}", u32::from(set)));
    let c = me.client(0);
    me.cn("cn-ov-nowait-connected", s, true);
    me.close(&[c]);
    me.cn("cn-ov-nowait-closed", s, true);
    me.close(&[s, event]);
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
    round1542(&mut me);
    round1571::round1571(&mut me);
    round1577::round1577(&mut me);
    round1577::round1604(&mut me);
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
            // (The client first: a listening end reads nothing, #2300.)
            call(&ctx, &mut m, "ConnectNamedPipe", &[s, 0]);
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
            // (The client first: a listening end reads nothing, #2300.)
            call(&ctx, &mut m, "ConnectNamedPipe", &[s, 0]);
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
