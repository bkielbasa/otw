//! NTDLL's alertable waits, NtAlertThread, NtTestAlert, NtQueueApcThread
//! and absolute timeouts (#1412), replayed against what Windows printed
//! for `apc1412.c` (`testdata/apc1412-windows.txt`, the same on Server
//! 2025 and 2022, 64-bit and 32-bit), for 64-bit and 32-bit programs.
//!
//! The probe's timeouts were 1000 ms; here they are a few milliseconds
//! (how long a call took is not replayed, only what it returned and which
//! calls it made). A call queued or an alert made "during" the wait by
//! another thread is made just before it here: the wait looks for both
//! first, and the wake-up that ends a parked wait is `wake_tests`'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/apc1412-windows.txt");
const CURRENT_THREAD: u64 = 0xFFFF_FFFF_FFFF_FFFE;
const ROUTINE: u64 = 0x0040_1000;
const TIMEOUT: u32 = 0x6000;
const HANDLES: u32 = 0x6100;
/// The probe's 1000 ms, shortened.
const SHORT_MS: u32 = 5;

/// A thread's memory that notes the calls made into the program (the
/// APC routines: made from inside the call here).
#[derive(Default)]
struct Noting {
    bytes: std::collections::BTreeMap<u32, u8>,
    wide: bool,
    calls: Vec<(u64, Vec<u64>)>,
}

impl GuestMemory for Noting {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        self.calls.push((u64::from(func), args.iter().map(|&a| u64::from(a)).collect()));
        Some(0)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        Some(0)
    }
    fn ptr_size(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }
    fn current_thread(&self) -> u32 {
        1
    }
}

struct Program {
    ctx: ApiContext,
    m: Noting,
    event: u32,
}

impl Program {
    fn new(wide: bool) -> Program {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        let mut m = Noting { wide, ..Noting::default() };
        let event = super::dispatch(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]).unwrap().value;
        assert_ne!(event, 0);
        Program { ctx, m, event }
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        let outcome = crate::win32::nt::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
    }

    fn k32(&mut self, name: &str, args: &[u32]) -> u32 {
        super::dispatch(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name}")).value
    }

    /// The probe's CALL, alertable or not, `ms` long (relative), or until
    /// the system time `at`.
    fn wait(&mut self, call: &str, alertable: bool, ms: u32, at: Option<u64>) -> u32 {
        let value = at.unwrap_or((-(i64::from(ms) * 10_000)) as u64);
        self.m.write_bytes(TIMEOUT, &value.to_le_bytes()).unwrap();
        let _ = self.m.write_ptr(HANDLES, u64::from(self.event));
        let (e, a) = (u64::from(self.event), u64::from(alertable));
        let (t, h) = (u64::from(TIMEOUT), u64::from(HANDLES));
        match call {
            "nwfso" => self.nt("NtWaitForSingleObject", &[e, a, t]),
            "nwfmo-any" => self.nt("NtWaitForMultipleObjects", &[1, h, 1, a, t]),
            "nwfmo-all" => self.nt("NtWaitForMultipleObjects", &[1, h, 0, a, t]),
            "ndelay" => self.nt("NtDelayExecution", &[a, t]),
            "wfsoex" => self.k32("WaitForSingleObjectEx", &[self.event, ms, alertable as u32]),
            "wfmoex-any" => self.k32("WaitForMultipleObjectsEx", &[1, HANDLES, 0, ms, alertable as u32]),
            "wfmoex-all" => self.k32("WaitForMultipleObjectsEx", &[1, HANDLES, 1, ms, alertable as u32]),
            "sleepex" => self.k32("SleepEx", &[ms, alertable as u32]),
            _ => panic!("{call}"),
        }
    }

    fn queue_user_apc(&mut self, data: u64) {
        assert_eq!(self.nt("QueueUserAPC", &[ROUTINE, CURRENT_THREAD, data]), 1);
    }

    fn alert(&mut self) {
        assert_eq!(self.nt("NtAlertThread", &[CURRENT_THREAD]), 0);
    }

    /// The probe's case: queued, alerted, signalled, then the call;
    /// NtTestAlert after it; SleepEx(0, TRUE) until nothing is left.
    fn case(&mut self, case: &str, call: &str, alertable: bool) -> String {
        if case.starts_with("set-") {
            self.k32("SetEvent", &[self.event]);
        }
        match case {
            "apc" | "set-apc" | "zero-apc" | "apc-alert" | "apc-during" => self.queue_user_apc(1),
            "apc3" => (1..=3).for_each(|i| self.queue_user_apc(i)),
            "ntapc" => assert_eq!(self.nt("NtQueueApcThread", &[CURRENT_THREAD, ROUTINE, 1, 2, 3]), 0),
            _ => {}
        }
        if matches!(case, "alert" | "set-alert" | "zero-alert" | "apc-alert" | "alert-during") {
            self.alert();
        }
        let ms = if case.starts_with("zero-") { 0 } else { SHORT_MS };
        let ret = self.wait(call, alertable, ms, None);
        let apcs = self.m.calls.len();
        let test = self.nt("NtTestAlert", &[]);
        let after = self.m.calls.len() - apcs;
        while self.k32("SleepEx", &[0, 1]) == crate::win32::apc::WAIT_IO_COMPLETION {}
        let left = self.m.calls.len() - apcs - after;
        format!("{case} {call} a{}: ret 0x{ret:08X} apcs {apcs} test 0x{test:08X} after {after} left {left}", u8::from(alertable))
    }
}

/// A Windows line without how long the call took.
fn untimed(line: &str) -> String {
    line.replace(" fast", "").replace(" slow", "")
}

fn replay_cases(wide: bool) {
    let mut lines = 0;
    for line in WINDOWS.lines().filter(|l| l.contains(" apcs ")) {
        let (head, _) = line.split_once(':').unwrap();
        let mut words = head.split(' ');
        let (case, call, a) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap());
        let mut program = Program::new(wide);
        assert_eq!(program.case(case, call, a == "a1"), untimed(line), "{} bits", if wide { 64 } else { 32 });
        lines += 1;
    }
    assert_eq!(lines, 192);
}

#[test]
fn alertable_waits_make_the_calls_queued_and_nt_waits_end_for_an_alert_as_windows_does_64_bit() {
    replay_cases(true);
}

#[test]
fn alertable_waits_make_the_calls_queued_and_nt_waits_end_for_an_alert_as_windows_does_32_bit() {
    replay_cases(false);
}

/// `kept CALL: first R1 second R2`: alerted, the call not alertable, then
/// alertable (0 ms each).
fn replay_kept(wide: bool) {
    for line in WINDOWS.lines().filter(|l| l.starts_with("kept ")) {
        let call = line["kept ".len()..].split(':').next().unwrap();
        let mut p = Program::new(wide);
        p.alert();
        let first = p.wait(call, false, 0, None);
        let second = p.wait(call, true, 0, None);
        assert_eq!(format!("kept {call}: first 0x{first:08X} second 0x{second:08X}"), line);
    }
}

#[test]
fn an_alert_is_kept_over_a_wait_that_is_not_alertable() {
    replay_kept(true);
    replay_kept(false);
}

/// `abs-past CALL`: a system time 1 s gone, at once; `abs-300 CALL`: one
/// ahead (here 30 ms), waited for until then.
#[test]
fn an_absolute_timeout_waits_until_that_system_time() {
    for wide in [true, false] {
        for line in WINDOWS.lines().filter(|l| l.starts_with("abs-")) {
            let (head, tail) = line.split_once(": ").unwrap();
            let (kind, call) = head.split_once(' ').unwrap();
            let ret = u32::from_str_radix(&tail[6..14], 16).unwrap();
            let mut p = Program::new(wide);
            let now = crate::win32::clock::now_filetime();
            let began = std::time::Instant::now();
            if kind == "abs-past" {
                assert_eq!(p.wait(call, false, 0, Some(now - 10_000_000)), ret, "{line}");
                assert!(began.elapsed() < std::time::Duration::from_secs(1), "{line}: at once");
            } else {
                assert_eq!(p.wait(call, false, 0, Some(now + 300_000)), ret, "{line}");
                assert!(began.elapsed() >= std::time::Duration::from_millis(25), "{line}: until then, not at once");
            }
        }
    }
}

#[test]
fn an_absolute_timeout_ends_at_once_for_a_signalled_object_however_far_ahead() {
    let mut p = Program::new(true);
    p.k32("SetEvent", &[p.event]);
    let year_ahead = crate::win32::clock::now_filetime() + 365 * 86_400 * 10_000_000;
    assert_eq!(p.wait("nwfso", false, 0, Some(year_ahead)), 0);
    assert_eq!(p.wait("nwfmo-all", false, 0, Some(year_ahead)), 0);
}

#[test]
fn nt_queue_apc_thread_calls_its_routine_with_its_three_arguments() {
    for wide in [true, false] {
        let mut p = Program::new(wide);
        assert_eq!(p.nt("NtQueueApcThread", &[CURRENT_THREAD, ROUTINE, 7, 8, 9]), 0);
        p.queue_user_apc(5);
        assert_eq!(p.wait("ndelay", true, SHORT_MS, None), crate::win32::apc::WAIT_IO_COMPLETION);
        assert_eq!(p.m.calls, vec![(ROUTINE, vec![7, 8, 9]), (ROUTINE, vec![5])], "in the order queued");
        assert_eq!(p.nt("NtAlertThread", &[0x1234]), 0xC000_0008);
    }
}
