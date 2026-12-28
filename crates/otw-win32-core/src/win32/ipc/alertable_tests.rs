//! `pipe2493.c` (#2493) replayed in a 64-bit and a 32-bit process, line
//! for line against what Windows Server 2025 printed
//! (`testdata/pipe2493-windows.txt`; Server 2022 and the x86 build the
//! same): GetOverlappedResultEx and GetOverlappedResult of a pipe read
//! while user APCs are queued to the calling thread.
//!
//! No clock: the thread comes off the CPU while its call waits, and what
//! the probe's helper thread did after a while is done then; a wait whose
//! time nothing else ends is told that its time is over.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::apc::APC_RETURN;
use crate::win32::own_code::testing::Noting;
use crate::win32::GuestMemoryAt;

const WINDOWS: &str = include_str!("../testdata/pipe2493-windows.txt");

/// `OTW_ApcReturn`, where the program calls from, and its stack there.
const RETURN: u32 = 0x7000_0430;
const CALLER: u64 = 0x0040_2000;
const SP: u32 = 0x6ad0_ff38;
/// The probe's two routines.
const COUNT_APC: u64 = 0x0040_1000;
const FEED_APC: u64 = 0x0040_1100;

const NAME: u64 = 0x1000;
const N: u64 = 0x1400;
const COUNT: u64 = 0x1500;
const BUF: u64 = 0x1600;
const TEXT: u64 = 0x1700;
const OV: u64 = 0x1800;

struct Probe {
    ctx: ApiContext,
    m: Noting,
    server: u64,
    client: u64,
    ran: u32,
}

impl Probe {
    fn new(wide: bool, op: char) -> Self {
        let ctx = ApiContext { builtin: std::rc::Rc::new([(APC_RETURN.to_string(), RETURN)].into_iter().collect()), ..ApiContext::default() };
        ctx.shared.borrow_mut().x64 = wide;
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let mut m = Noting::new(wide);
        m.thread = crate::win32::tid::next_id();
        let mut p = Self { ctx, m, server: 0, client: 0, ran: 0 };
        let name = format!("\\\\.\\pipe\\pipe2493-{}\0", crate::win32::tid::next_id());
        p.m.write_bytes_at(NAME, name.as_bytes()).unwrap();
        p.m.write_bytes_at(TEXT, b"abcde").unwrap();
        p.server = p.call("CreateNamedPipeA", &[NAME, 0x4000_0003, 0, 1, 64, 64, 0, 0]).0;
        p.client = p.call("CreateFileA", &[NAME, 0xC000_0000, 0, 0, 3, 0, 0]).0;
        let event = if op == 'n' { 0 } else { p.call("CreateEventA", &[0, 1, 0, 0]).0 };
        p.m.write_bytes_at(OV, &[0; 32]).unwrap();
        let ptr = u64::from(p.m.ptr_size());
        p.m.write_ptr_at(OV + 2 * ptr + 8, event).unwrap();
        if op == 'd' {
            p.feed();
        }
        p.call("ReadFile", &[p.server, BUF, 5, N, OV]);
        if op == 'e' {
            p.call("SetEvent", &[event]);
        }
        p
    }

    /// One call as the program makes it, its routines not made: what it
    /// returned and the last error it left.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        let dll = if name.starts_with("Nt") { "ntdll.dll" } else { "KERNEL32.dll" };
        let wide = self.m.wide;
        let args = if wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        if name != APC_RETURN {
            self.m.at_entry(SP, CALLER);
        }
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = loop {
            (self.m.resumed, self.m.resumed_full, self.m.suspended) = (None, None, false);
            let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
            // (Off the CPU with no wait: a 64-bit thread's time slice was
            // over, `sync::preempt`, and the call is made again.)
            if !self.m.suspended || self.ctx.shared.borrow().sync.waits.contains_key(&self.m.thread) {
                break outcome;
            }
        };
        (outcome.wide.unwrap_or(u64::from(outcome.value)), self.ctx.shared.borrow().last_error)
    }

    /// Where the thread goes on: a routine, or the call's caller with its
    /// result; none, the call returned as calls do.
    fn went(&self) -> Option<(u64, u64)> {
        match (&self.m.resumed, &self.m.resumed_full) {
            (Some(narrow), _) => Some((u64::from(narrow.eip), narrow.regs.map_or(0, |r| u64::from(r[0])))),
            (_, Some(full)) => Some((full.rip, full.gpr[0])),
            _ => None,
        }
    }

    /// `call`, the routines it makes on its way out run.
    fn whole(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        let (mut value, mut error) = self.call(name, args);
        while let Some((at, result)) = self.went() {
            if at == CALLER {
                value = result;
                break;
            }
            self.ran += 1;
            let (resumed, full) = (self.m.resumed, self.m.resumed_full.clone());
            if at == FEED_APC {
                self.feed();
            }
            // (Whatever a routine leaves as the last error.)
            self.call("SetLastError", &[0xBAD]);
            (self.m.resumed, self.m.resumed_full) = (resumed, full);
            self.m.returned(0);
            error = self.call(APC_RETURN, &[]).1;
        }
        (value, error)
    }

    fn feed(&mut self) {
        assert_eq!(self.call("WriteFile", &[self.client, TEXT, 5, N, 0]).0, 1);
    }

    fn queue(&mut self, routine: u64) {
        assert_eq!(self.call("QueueUserAPC", &[routine, 0xFFFF_FFFF_FFFF_FFFE, 0]).0, 1);
    }

    /// Whether the scheduler would run the thread, off the CPU, now
    /// (it finishes the operations whose data came first), its time not
    /// over however long the test took: the clock is at 0.
    fn can_go(&mut self) -> bool {
        poll(&self.ctx, &mut self.m);
        let thread = self.m.thread;
        sync::can_go(&self.ctx, &mut self.m, thread, 0, false)
    }

    /// The probe's `one`: the line it prints, `key` its scenario.
    fn one(wide: bool, key: &str) -> String {
        let words: Vec<&str> = key.split(' ').collect();
        let [op, call, time, alertable, queued] = words[..] else { panic!("{key}") };
        let op = op.chars().next().unwrap();
        let ms = if time == "inf" { u32::MAX } else { time.parse().unwrap() };
        let mut p = Probe::new(wide, op);
        match queued {
            "q1" => p.queue(COUNT_APC),
            "q3" => (0..3).for_each(|_| p.queue(COUNT_APC)),
            "qf" => p.queue(FEED_APC),
            _ => {}
        }
        if matches!(queued, "qa" | "qb") {
            if queued == "qb" {
                p.queue(COUNT_APC);
            }
            p.call("NtAlertThread", &[0xFFFF_FFFF_FFFF_FFFE]);
        }
        // What the probe's helper thread does, in turn.
        let mut to_queue = queued == "qw";
        let mut to_feed = ms == u32::MAX && op != 'd';
        p.m.write_u32_at(COUNT, 0xDEAD).unwrap();
        let (name, args) = match call {
            "x" => ("GetOverlappedResultEx", vec![p.server, OV, COUNT, u64::from(ms), u64::from(alertable == "a1")]),
            _ => ("GetOverlappedResult", vec![p.server, OV, COUNT, u64::from(ms != 0)]),
        };
        let (ret, gle) = loop {
            p.m.suspends = true;
            let answer = p.whole(name, &args);
            p.m.suspends = false;
            if !p.m.suspended {
                break answer;
            }
            assert!(!p.can_go(), "{key}: nothing came yet");
            if to_queue {
                p.queue(COUNT_APC);
                to_queue = false;
                // (Only an alertable wait ends for it.)
                assert_eq!(p.can_go(), alertable == "a1", "{key}: an APC queued");
            } else if to_feed {
                p.feed();
                to_feed = false;
                assert!(p.can_go(), "{key}: the read done");
            } else {
                assert_ne!(ms, u32::MAX, "{key}: nothing ends it");
                woken::time_over(&p.ctx);
            }
            let thread = p.m.thread;
            p.ctx.shared.borrow_mut().sync.waits.remove(&thread);
        };
        let ran = std::mem::take(&mut p.ran);
        let count = p.m.read_u32_at(COUNT).unwrap();
        // (A read whose data a routine wrote is written into its
        // OVERLAPPED at the process's next look, not by the write itself.)
        poll(&p.ctx, &mut p.m);
        let status = p.m.read_ptr_at(OV).unwrap();
        let (again, error) = p.whole("GetOverlappedResultEx", &[p.server, OV, N, 0, 1]);
        assert_eq!(p.ran, 0);
        p.whole("SleepEx", &[0, 1]);
        let line = format!("{key}: ret {ret} gle {gle} count {count:x} ran {ran} status {status:x} again {again} {error} after {}", p.ran);
        p.call("CancelIo", &[p.server]);
        p.call("CloseHandle", &[p.client]);
        p.call("CloseHandle", &[p.server]);
        line
    }
}

fn replay(wide: bool) {
    let mut wrong = Vec::new();
    let mut lines = 0;
    for windows in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (key, _) = windows.split_once(": ").unwrap();
        lines += 1;
        let otw = Probe::one(wide, key);
        if otw != windows {
            wrong.push(format!("Windows {windows}\nOTW     {otw}"));
        }
    }
    assert_eq!(lines, 58);
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_64_bit_programs_waits_answer_as_on_windows() {
    replay(true);
}

#[test]
fn a_32_bit_programs_waits_answer_as_on_windows() {
    replay(false);
}

/// A thread that cannot come off the CPU (inside a callback) waits where
/// it is, and a timer's routine that comes due meanwhile ends its wait.
#[test]
fn a_timers_routine_ends_a_wait_in_place() {
    for wide in [true, false] {
        let mut p = Probe::new(wide, 'p');
        let timer = p.call("CreateWaitableTimerW", &[0, 1, 0]).0;
        // (Due 1 ms from now.)
        p.m.write_bytes_at(BUF + 0x40, &(-10_000i64).to_le_bytes()).unwrap();
        assert_eq!(p.call("SetWaitableTimer", &[timer, BUF + 0x40, 0, COUNT_APC, 0, 0]).0, 1);
        let answer = p.whole("GetOverlappedResultEx", &[p.server, OV, COUNT, u64::from(u32::MAX), 1]);
        assert_eq!((answer, p.ran), ((0, WAIT_IO_COMPLETION), 1));
        assert_eq!(p.m.read_ptr_at(OV), Some(STATUS_PENDING), "the read goes on");
    }
}

/// The time of a wait its APCs ended is not the next one's.
#[test]
fn a_wait_its_apcs_ended_leaves_no_time_behind() {
    let mut p = Probe::new(true, 'p');
    let args = [p.server, OV, COUNT, 5000, 1];
    p.m.suspends = true;
    p.whole("GetOverlappedResultEx", &args);
    assert!(p.m.suspended && woken::timed(&p.ctx) == 1);
    p.m.suspends = false;
    p.queue(COUNT_APC);
    assert_eq!(p.whole("GetOverlappedResultEx", &args), (0, WAIT_IO_COMPLETION));
    assert_eq!(woken::timed(&p.ctx), 0);
    assert!(!woken::is_parked(p.ctx.shared.borrow().pid, p.m.thread));
}
