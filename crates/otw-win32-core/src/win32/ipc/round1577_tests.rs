//! Round w1577 of `pipe1518.c` (#1577, #1578): WaitNamedPipe of a pipe
//! whose instances are busy, disconnected or closing, and the calls on a
//! synchronous end that wait for another thread's, replayed line for line
//! (the probe's q threads are contexts of the same pid on threads of the
//! test's; its Sleep(200) is the look that the call waits).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What a q thread's call gave: its value, last error, count, second
/// output, what it read, how long it took.
type Gave = (u64, u32, u32, u32, Vec<u8>, std::time::Duration);

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Read,
    Write,
    Peek,
    Flush,
    State,
    Info,
    SetState,
    Close,
    Disconnect,
    Connect,
    Wait,
}

impl Kind {
    fn label(self) -> &'static str {
        ["read", "write", "peek", "flush", "state", "info", "setstate", "close", "disconnect", "connect", "wait"][self as usize]
    }
}

struct Q {
    pid: u32,
    thread: u32,
    kind: Kind,
    expect: u32,
    done: Option<Gave>,
    rx: ::std::sync::mpsc::Receiver<Gave>,
}

impl Q {
    fn poll(&mut self) -> bool {
        if self.done.is_none() {
            self.done = self.rx.try_recv().ok();
        }
        self.done.is_some()
    }

    /// Whether it waits in its call (or for its turn), as the probe's
    /// look 200 ms after it began: until it returned or waits.
    fn waits(&mut self) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            // (Late only if neither by the deadline, as in `q_end`.)
            let late = std::time::Instant::now() >= deadline;
            if self.poll() {
                return false;
            }
            let (pid, thread) = (self.pid, self.thread);
            // (A write waiting for room shows in its pipe a moment before
            // it holds its end: only then do the calls behind it wait,
            // #1733. Looked at first, so a hold seen belongs to it.)
            let holds = turn::holds(pid, thread);
            let writing = holds && kobj::with(|k| k.pipes.values().any(|p| (0..2).any(|to| p.stalled[to].iter().any(|s| s.pid == pid && s.thread == thread && !s.cancelled && !p.stall_done(to, s)))));
            // (A call whose turn came is about to go, as it has gone on
            // Windows by the probe's Sleep(300).)
            // (A call queued behind one that was cancelled goes once that
            // returns: its thread, not yet back on the CPU, does not make
            // the queued one wait, as it has not on Windows by the
            // Sleep(200).)
            let ending = |p: u32, t: u32| {
                cancel::is_cancelled_blocked(p, t) || kobj::with(|k| k.pipes.values().any(|pipe| (0..2).any(|to| pipe.stalled[to].iter().any(|s| s.pid == p && s.thread == t && s.cancelled))))
            };
            let queued = turn::waits_for_turn(pid, thread, ending);
            if writing || cancel::is_blocked(pid, thread) || queued || wait_named::is_waiting(pid, thread) {
                return true;
            }
            assert!(!late, "the call neither returned nor waits");
            ::std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// The time limit of a q thread's WaitNamedPipe that the probe ended
/// before its limit (5000 or 3000 ms there) by what the test does next:
/// longer than any real wait, so that a test kept off the CPU a few
/// seconds under load does not see it out of time first (#1733: `w-gone`
/// with ERROR_SEM_TIMEOUT). It still ends before it, `took=some`.
const WAITS_ON: u32 = 600_000;

/// The probe's took(): none, its timeout, or some time in between.
fn took(ms: u128, expect: u32) -> &'static str {
    let expect = u128::from(expect);
    if ms + 20 >= expect {
        return if ms < expect + 1500 { "timeout" } else { "long" };
    }
    if ms < 20 { "none" } else { "some" }
}

/// `%#lx`: 0 without its 0x.
fn hex(value: u32) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

impl Me {
    fn q(&mut self, kind: Kind, h: u64, len: u64, ms: u32, expect: u32) -> Q {
        let (pid, wide) = (self.ctx.shared.borrow().pid, self.wide);
        let name = self.m.read_bytes(NAME as u32, 200).unwrap();
        let thread = crate::win32::tid::next_id();
        let (tx, rx) = ::std::sync::mpsc::channel();
        ::std::thread::spawn(move || {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = wide;
            ctx.shared.borrow_mut().pid = pid;
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let mut m = ThreadMemory { memory: Sparse::new(if wide { 8 } else { 4 }), thread, stop };
            m.write_bytes(BIG as u32, &[b'w'; 20000]).unwrap();
            m.write_bytes(NAME as u32, &name).unwrap();
            for at in [N, N2] {
                m.write_u32(at as u32, DEAD).unwrap();
            }
            m.write_u32(N4 as u32, 0).unwrap();
            ctx.shared.borrow_mut().last_error = DEAD;
            let (name, args) = match kind {
                Kind::Read => ("ReadFile", vec![h, BUF, len, N, 0]),
                Kind::Write => ("WriteFile", vec![h, BIG, len, N, 0]),
                Kind::Peek => ("PeekNamedPipe", vec![h, BUF, 128, N, N2, 0]),
                Kind::Flush => ("FlushFileBuffers", vec![h]),
                Kind::State => ("GetNamedPipeHandleStateA", vec![h, N2, N, 0, 0, 0, 0]),
                Kind::Info => ("GetNamedPipeInfo", vec![h, N2, N, 0, 0]),
                Kind::SetState => ("SetNamedPipeHandleState", vec![h, N4, 0, 0]),
                Kind::Close => ("CloseHandle", vec![h]),
                Kind::Disconnect => ("DisconnectNamedPipe", vec![h]),
                Kind::Connect => ("ConnectNamedPipe", vec![h, 0]),
                Kind::Wait => ("WaitNamedPipeA", vec![NAME, u64::from(ms)]),
            };
            let args = if wide { Args::new(args, true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
            let import = crate::win32::ImportName::ByName(name.into());
            let began = std::time::Instant::now();
            let outcome = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &args, 0).expect(name);
            let took = began.elapsed();
            let ret = if wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) };
            let gle = ctx.shared.borrow().last_error;
            let (n, a) = (m.read_u32(N as u32).unwrap(), m.read_u32(N2 as u32).unwrap());
            let data = if n != DEAD { m.read_bytes(BUF as u32, n.min(40) as usize).unwrap_or_default() } else { Vec::new() };
            let _ = tx.send((ret, gle, n, a, data, took));
        });
        let mut q = Q { pid, thread, kind, expect, done: None, rx };
        q.waits();
        if kind == Kind::Wait {
            // (The probe's Sleep(200) before what ends the wait.)
            ::std::thread::sleep(std::time::Duration::from_millis(50));
        }
        q
    }

    fn q_still(&mut self, label: &str, q: &mut Q) {
        let waits = q.waits();
        self.lines.push(format!("{label} waits={}", u32::from(waits)));
    }

    /// The probe's q_end: what it gave once it returned; one still waiting
    /// a while later is cancelled (CancelSynchronousIo) first.
    ///
    /// Still waiting is not told by the clock (#2017: a call let go by what
    /// the test did before, kept off the CPU 300 ms under load, was taken
    /// for one that waits and CancelSynchronousIo found it in no I/O,
    /// `cancelled=2`): only a blocking read or connect waits for good on
    /// Windows here, and it does once it has looked again after all that
    /// the test did (its second look since: the first may have begun
    /// before) and waits on. Any other call returns.
    fn q_end(&mut self, label: &str, q: &mut Q) {
        let (since, _) = cancel::looks(q.pid, q.thread);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut stuck = false;
        loop {
            // (Out of time only if the call had not returned or come to
            // wait by the deadline: the clock is read before the look, so
            // the test's own thread kept off the CPU past the deadline
            // between a look and the check does not fail a call that
            // returned meanwhile, #2133.)
            let late = std::time::Instant::now() >= deadline;
            if q.poll() {
                break;
            }
            let (looks, waits) = cancel::looks(q.pid, q.thread);
            if waits && looks >= since + 2 {
                stuck = true;
                break;
            }
            assert!(!late, "{label}: the call neither returns nor waits in a read or connect");
            // (A waiting call looks again at a change only, not on a
            // timer, #2231: one nudges it.)
            kobj::notify();
            ::std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let mut cancelled = 0;
        if stuck && !q.poll() {
            let handle = 0x7_7772;
            self.ctx.shared.borrow_mut().sync.objects.insert(handle, crate::win32::sync::Object::Thread { id: q.thread, exit: None });
            cancelled = if self.call("CancelSynchronousIo", &[u64::from(handle)]) != 0 { 1 } else { 2 };
            self.ctx.shared.borrow_mut().sync.objects.remove(&handle);
        }
        let (ret, gle, n, a, data, ms) = q.done.take().unwrap_or_else(|| q.rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the call returns"));
        let mut line = format!("{label} ended=1 cancelled={cancelled} ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { gle });
        match q.kind {
            Kind::Read | Kind::Write => {
                line += &format!(" n={n}");
                if q.kind == Kind::Read && n != DEAD {
                    let text: String = data.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect();
                    line += &format!(" data=\"{text}\"");
                }
            }
            Kind::Peek => line += &format!(" n={n} avail={a}"),
            Kind::State => line += &format!(" state={} instances={n}", hex(a)),
            Kind::Info => line += &format!(" flags={} out={n}", hex(a)),
            Kind::Wait => line += &format!(" took={}", took(ms.as_millis(), q.expect)),
            _ => {}
        }
        self.lines.push(line);
    }

    fn wnpt(&mut self, label: &str, ms: u32, expect: u32) {
        // Whether it answered at once is whether it began a wait, not how
        // fast the host was; one that did wait ended with its timeout.
        let (before, began) = (wait_named::begun(), std::time::Instant::now());
        let (ret, gle) = self.checked("WaitNamedPipeA", &[NAME, u64::from(ms)], false);
        let took = if wait_named::begun() == before {
            "none"
        } else {
            assert!(began.elapsed().as_millis() + 20 >= u128::from(expect), "{label}: timed out early");
            "timeout"
        };
        let line = Self::res(label, ret, gle) + &format!(" took={took}");
        self.lines.push(line);
    }

    fn named(&mut self, timeout: u64, size: u64) -> u64 {
        self.call("CreateNamedPipeA", &[NAME, 3, 0, 4, size, size, timeout, 0])
    }

    /// The probe's s_case.
    fn s_case(&mut self, p: &str, kind: Kind, on_client: bool, dup: bool) {
        let s = self.new_server(0, 0, 512);
        let c = self.open(&format!("{p}-open"), 0);
        let h = if on_client { c } else { s };
        let other = if on_client { s } else { c };
        let d = dup.then(|| {
            let me = if self.wide { u64::MAX } else { 0xFFFF_FFFF };
            assert_eq!(self.call("DuplicateHandle", &[me, h, me, HANDLES, 0, 0, 2]), 1);
            self.m.read_ptr(HANDLES as u32).unwrap()
        });
        let mut read = self.q(Kind::Read, h, 64, 0, 0);
        let mut call = self.q(kind, d.unwrap_or(h), 2, 0, 0);
        self.q_still(&format!("{p}-{}", kind.label()), &mut call);
        self.wr(&format!("{p}-go"), other, b"go");
        self.q_end(&format!("{p}-read"), &mut read);
        self.q_end(&format!("{p}-{}-end", kind.label()), &mut call);
        self.pk(&format!("{p}-after"), other, 64);
        if let Some(d) = d.filter(|_| kind != Kind::Close) {
            self.close(&[d]);
        }
        if dup || kind != Kind::Close {
            self.close(&[h]);
        }
        self.close(&[other]);
    }

    /// The probe's a_case.
    fn a_case(&mut self, p: &str, kind: Kind) {
        let (r, w) = self.anonymous_pipe();
        let mut read = self.q(Kind::Read, r, 64, 0, 0);
        let mut call = self.q(kind, r, 2, 0, 0);
        self.q_still(&format!("{p}-{}", kind.label()), &mut call);
        self.wr(&format!("{p}-go"), w, b"go");
        self.q_end(&format!("{p}-read"), &mut read);
        self.q_end(&format!("{p}-{}-end", kind.label()), &mut call);
        if kind != Kind::Close {
            self.close(&[r]);
        }
        self.close(&[w]);
    }

    /// The probe's c_case.
    fn c_case(&mut self, p: &str, kind: Kind) {
        let s = self.new_server(0, 0, 512);
        let mut connect = self.q(Kind::Connect, s, 0, 0, 0);
        let mut call = self.q(kind, s, 2, 0, 0);
        self.q_still(&format!("{p}-{}", kind.label()), &mut call);
        let c = self.open(&format!("{p}-open"), 0);
        self.q_end(&format!("{p}-connect"), &mut connect);
        self.q_end(&format!("{p}-{}-end", kind.label()), &mut call);
        if c as u32 != u32::MAX {
            self.close(&[c]);
        }
        if kind != Kind::Close {
            self.close(&[s]);
        }
    }
}

/// What round k1604 holds an end with: a ReadFile of the server end, a
/// ConnectNamedPipe of it, a WriteFile of the client end waiting for
/// room (16 bytes).
#[derive(Clone, Copy, PartialEq)]
enum Holder {
    Read,
    Connect,
    Write,
}

/// What round k1604 does to the call queued behind it.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// CancelSynchronousIo of the queued call's thread.
    Csi,
    /// CancelIoEx(handle, NULL) of the holder's handle.
    Cix,
    /// CancelIoEx(handle, NULL) of the queued call's duplicate.
    CixDup,
    /// CloseHandle of the queued call's duplicate.
    CloseDup,
    /// CancelSynchronousIo of the holder's thread.
    CsiHolder,
}

impl Me {
    /// The probe's k_case (round k1604, #1604).
    fn k_case(&mut self, holder: Holder, kind: Kind, how: How) {
        let p = format!(
            "k-{}-{}-{}",
            ["read", "connect", "write"][holder as usize],
            kind.label(),
            ["csi", "cix", "cixdup", "closedup", "csiholder"][how as usize]
        );
        let s = if holder == Holder::Write {
            self.name();
            self.named(0, 16)
        } else {
            self.new_server(0, 0, 512)
        };
        let mut c = (holder != Holder::Connect).then(|| self.open(&format!("{p}-open"), 0));
        let h = if holder == Holder::Write { c.unwrap() } else { s };
        let d = matches!(how, How::CixDup | How::CloseDup).then(|| {
            let me = if self.wide { u64::MAX } else { 0xFFFF_FFFF };
            assert_eq!(self.call("DuplicateHandle", &[me, h, me, HANDLES, 0, 0, 2]), 1);
            self.m.read_ptr(HANDLES as u32).unwrap()
        });
        let (first, len) = match holder {
            Holder::Read => (Kind::Read, 64),
            Holder::Connect => (Kind::Connect, 0),
            Holder::Write => (Kind::Write, 100),
        };
        let mut held = self.q(first, h, len, 0, 0);
        let mut queued = self.q(kind, d.unwrap_or(h), 2, 0, 0);
        self.q_still(&format!("{p}-queued"), &mut queued);
        let label = format!("{p}-{}", ["csi", "cix", "cixdup", "closedup", "csiholder"][how as usize]);
        match how {
            How::Csi => self.csi(&label, queued.thread),
            How::Cix => self.one(&label, "CancelIoEx", &[h, 0], false),
            How::CixDup => self.one(&label, "CancelIoEx", &[d.unwrap(), 0], false),
            How::CloseDup => self.one(&label, "CloseHandle", &[d.unwrap()], false),
            How::CsiHolder => self.csi(&label, held.thread),
        }
        self.q_still(&format!("{p}-holder-after"), &mut held);
        self.q_still(&format!("{p}-queued-after"), &mut queued);
        match holder {
            Holder::Read => self.wr(&format!("{p}-go"), c.unwrap(), b"go"),
            Holder::Connect => c = Some(self.open(&format!("{p}-go"), 0)),
            Holder::Write => self.rdbig(&format!("{p}-go"), s, 100),
        }
        let other = if holder == Holder::Write { s } else { c.unwrap() };
        self.q_end(&format!("{p}-holder"), &mut held);
        self.q_end(&format!("{p}-end"), &mut queued);
        self.pk(&format!("{p}-other-peek"), other, 64);
        if kind == Kind::Close {
            self.one(&format!("{p}-close-again"), "CloseHandle", &[d.unwrap_or(h)], false);
        } else if let Some(d) = d.filter(|_| how != How::CloseDup) {
            self.close(&[d]);
        }
        if kind != Kind::Close || d.is_some() {
            self.close(&[h]);
        }
        self.close(&[other]);
    }
}

/// Round k1604 (#1604): a call queued behind another thread's blocking
/// call on a synchronous end, cancelled by CancelSynchronousIo or
/// CancelIoEx, or its duplicate closed meanwhile.
pub(super) fn round1604(me: &mut Me) {
    for kind in [Kind::Read, Kind::Write, Kind::Peek, Kind::State, Kind::Connect, Kind::Disconnect, Kind::Close] {
        me.k_case(Holder::Read, kind, How::Csi);
    }
    me.k_case(Holder::Read, Kind::Read, How::Cix);
    me.k_case(Holder::Read, Kind::Write, How::Cix);
    me.k_case(Holder::Read, Kind::Close, How::Cix);
    me.k_case(Holder::Read, Kind::Read, How::CixDup);
    me.k_case(Holder::Read, Kind::Write, How::CixDup);
    me.k_case(Holder::Read, Kind::Read, How::CloseDup);
    me.k_case(Holder::Read, Kind::Write, How::CloseDup);
    me.k_case(Holder::Read, Kind::Write, How::CsiHolder);
    me.k_case(Holder::Connect, Kind::State, How::Csi);
    me.k_case(Holder::Connect, Kind::Write, How::Csi);
    me.k_case(Holder::Connect, Kind::State, How::Cix);
    me.k_case(Holder::Write, Kind::Read, How::Csi);
    me.k_case(Holder::Write, Kind::Write, How::Csi);
    me.k_case(Holder::Write, Kind::Read, How::Cix);
}

pub(super) fn round1577(me: &mut Me) {
    // WaitNamedPipe: no such pipe; an instance listening; all busy.
    me.name();
    me.wnpt("w-none", 100, 100);
    let s = me.server(0, 0, 4, 512);
    me.wnpt("w-listening", 100, 100);
    let c = me.open("w-busy-open", 0);
    me.wnpt("w-busy-100", 100, 100);
    me.wnpt("w-busy-default", 0, 50);
    // A new instance comes while it waits.
    let mut wait = me.q(Kind::Wait, 0, 0, WAITS_ON, WAITS_ON);
    me.q_still("w-new-waits", &mut wait);
    let s2 = me.named(0, 512);
    me.q_end("w-new", &mut wait);
    let c2 = me.open("w-new-open", 0);
    me.close(&[c2, s2]);
    // The instance disconnected; ConnectNamedPipe on another thread.
    me.one("w-disc", "DisconnectNamedPipe", &[s], false);
    me.wnpt("w-disc-100", 100, 100);
    let mut wait = me.q(Kind::Wait, 0, 0, u32::MAX, u32::MAX);
    me.q_still("w-forever-waits", &mut wait);
    let mut connect = me.q(Kind::Connect, s, 0, 0, 0);
    me.q_end("w-forever", &mut wait);
    let c2 = me.open("w-forever-open", 0);
    me.q_end("w-forever-connect", &mut connect);
    me.close(&[c2, c, s]);
    // The default timeout CreateNamedPipe gave (300 ms).
    me.name();
    let s = me.named(300, 512);
    let c = me.open("w-300-open", 0);
    me.wnpt("w-300-default", 0, 300);
    me.wnpt("w-300-given", 100, 100);
    // The pipe goes while it waits.
    let mut wait = me.q(Kind::Wait, 0, 0, WAITS_ON, WAITS_ON);
    me.q_still("w-gone-waits", &mut wait);
    me.close(&[c, s]);
    me.q_end("w-gone", &mut wait);
    me.wnpt("w-gone-after", 100, 100);
    // The client closed, the server end not yet disconnected.
    let s = me.new_server(0, 0, 512);
    let c = me.open("w-closing-open", 0);
    me.close(&[c]);
    me.wnpt("w-closing-100", 100, 100);
    let c = me.open("w-closing-open-again", 0);
    assert_eq!(c as u32, u32::MAX);
    me.one("w-closing-disc", "DisconnectNamedPipe", &[s], false);
    let mut wait = me.q(Kind::Wait, 0, 0, WAITS_ON, WAITS_ON);
    let mut connect = me.q(Kind::Connect, s, 0, 0, 0);
    me.q_end("w-closing-connect-wait", &mut wait);
    let c = me.open("w-closing-reopen", 0);
    me.q_end("w-closing-connect", &mut connect);
    me.close(&[c, s]);

    // Calls on a synchronous end another thread is reading.
    me.s_case("s-read", Kind::Read, false, false);
    me.s_case("s-write", Kind::Write, false, false);
    me.s_case("s-peek", Kind::Peek, false, false);
    me.s_case("s-flush", Kind::Flush, false, false);
    me.s_case("s-state", Kind::State, false, false);
    me.s_case("s-info", Kind::Info, false, false);
    me.s_case("s-setstate", Kind::SetState, false, false);
    me.s_case("s-connect", Kind::Connect, false, false);
    me.s_case("s-disconnect", Kind::Disconnect, false, false);
    me.s_case("s-close", Kind::Close, false, false);
    me.s_case("s-client-write", Kind::Write, true, false);
    me.s_case("s-client-peek", Kind::Peek, true, false);
    me.s_case("s-client-close", Kind::Close, true, false);
    me.s_case("s-dup-write", Kind::Write, false, true);
    me.s_case("s-dup-close", Kind::Close, false, true);
    me.a_case("a-read", Kind::Read);
    me.a_case("a-peek", Kind::Peek);
    me.a_case("a-close", Kind::Close);
    me.c_case("s-conn-state", Kind::State);
    me.c_case("s-conn-write", Kind::Write);
    me.c_case("s-conn-close", Kind::Close);

    // A write waiting for room (16 bytes) on a client end; a read of the
    // same end from another thread; the server then writes, then reads.
    me.name();
    let s = me.named(0, 16);
    let c = me.open("s-full-open", 0);
    let mut write = me.q(Kind::Write, c, 100, 0, 0);
    let mut read = me.q(Kind::Read, c, 64, 0, 0);
    me.q_still("s-full-read", &mut read);
    me.wr("s-full-server-write", s, b"rr");
    me.q_still("s-full-read-after-write", &mut read);
    me.rdbig("s-full-server-read", s, 100);
    me.q_end("s-full-write", &mut write);
    me.q_end("s-full-read-end", &mut read);
    me.close(&[c, s]);
    // An anonymous pipe's write end waiting for room, closed meanwhile.
    let (r, w) = me.anonymous_pipe();
    let mut write = me.q(Kind::Write, w, 10000, 0, 0);
    let mut close = me.q(Kind::Close, w, 0, 0, 0);
    me.q_still("a-full-close", &mut close);
    me.rdbig("a-full-drain", r, 20000);
    me.q_end("a-full-write", &mut write);
    me.q_end("a-full-close-end", &mut close);
    me.rdbig("a-full-drain-after", r, 20000);
    me.close(&[r]);
}
