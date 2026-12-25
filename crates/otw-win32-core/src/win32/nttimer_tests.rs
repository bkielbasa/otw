//! NtCreateTimer, NtSetTimer, NtQueryTimer and NtCancelTimer (#1894),
//! replayed against what `msys1894.c timer` printed on Windows
//! (`testdata/msys1894-windows.txt`, Server 2025 x64; Server 2022 and the
//! x86 builds printed the same): the same steps, printed the same way,
//! for 64- and 32-bit processes. The clock is held and moved on by hand
//! (`clock::pass`): where the probe waited for its timer, the test moves
//! the clock past the due time and waits with no time-out.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{clock, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/msys1894-windows.txt");
const OUT: u64 = 0x1000;
const DUE: u64 = 0x1100;
const PREVIOUS: u64 = 0x1200;
const INFO: u64 = 0x1300;
const RETURNED: u64 = 0x1400;
/// The probe's due time: 200 ms, in 100 ns units.
const DUE_TIME: i64 = 2_000_000;

struct Process {
    ctx: ApiContext,
    memory: Sparse,
}

impl Process {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        ctx.shared.borrow_mut().needs_nt = true;
        Self { ctx, memory: Sparse::new(ptr) }
    }

    fn nt(&mut self, name: &str, args: &[u64]) -> u32 {
        crate::win32::nt::call(&self.ctx, &mut self.memory, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap() as u32
    }

    fn kernel32(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    }

    /// WaitForSingleObject with no time-out: 0 signalled, 0x102 not.
    fn wait_now(&mut self, handle: u32) -> u32 {
        self.kernel32("WaitForSingleObject", &[handle, 0])
    }

    /// NtSetTimer due in `due` (100 ns units: negative relative,
    /// positive a FILETIME), every `period` ms, the previous state's out
    /// at `previous` (0: none).
    fn set(&mut self, handle: u32, due: i64, period: u32, previous: u64) -> u32 {
        self.memory.write_bytes(DUE as u32, &due.to_le_bytes()).unwrap();
        self.memory.write_bytes(PREVIOUS as u32, &[0x55]).unwrap();
        self.nt("NtSetTimer", &[u64::from(handle), DUE, 0, 0, 0, u64::from(period), previous])
    }

    fn previous(&mut self) -> u8 {
        self.memory.read_bytes(PREVIOUS as u32, 1).unwrap()[0]
    }

    fn cancel(&mut self, handle: u32, previous: u64) -> u32 {
        self.memory.write_bytes(PREVIOUS as u32, &[0x55]).unwrap();
        self.nt("NtCancelTimer", &[u64::from(handle), previous])
    }

    /// NtQueryTimer's line as the probe prints it.
    fn query(&mut self, when: &str, handle: u32) -> String {
        self.memory.write_bytes(INFO as u32, &[0xCC; 16]).unwrap();
        self.memory.write_u32(RETURNED as u32, 0xFFFF).unwrap();
        let status = self.nt("NtQueryTimer", &[u64::from(handle), 0, INFO, 16, RETURNED]);
        let info = self.memory.read_bytes(INFO as u32, 16).unwrap();
        let remaining = i64::from_le_bytes(info[..8].try_into().unwrap());
        let returned = self.memory.read_u32(RETURNED as u32).unwrap();
        format!("query {when}: status 0x{status:08x} returned {returned} state {} remaining {}", info[8], if status == 0 { bucket(remaining) } else { "-" })
    }

    /// NtQueryTimer with `length` and `class`: status and returned.
    fn query_with(&mut self, handle: u32, class: u64, length: u64) -> (u32, u32) {
        self.memory.write_u32(RETURNED as u32, 0xFFFF).unwrap();
        let status = self.nt("NtQueryTimer", &[u64::from(handle), class, INFO, length, RETURNED]);
        (status, self.memory.read_u32(RETURNED as u32).unwrap())
    }
}

fn bucket(remaining: i64) -> &'static str {
    match remaining {
        r if r < 0 && r > -DUE_TIME => "negative, within the due time",
        r if r < 0 => "negative, beyond the due time",
        0 => "zero",
        r if r <= DUE_TIME => "positive, within the due time",
        _ => "positive, beyond the due time",
    }
}

/// The probe's `timer` round, by OTW.
fn timer_round(p: &mut Process) -> Vec<String> {
    let mut lines = vec!["sizeof TIMER_BASIC_INFORMATION 16".to_string()];
    for kind in 0..3u64 {
        p.memory.write_bytes(OUT as u32, &[0; 8]).unwrap();
        let status = p.nt("NtCreateTimer", &[OUT, 0x1F_0003, 0, kind]);
        let handle = p.memory.read_ptr(OUT as u32).unwrap() as u32;
        lines.push(format!("create type {kind}: status 0x{status:08x} handle {}", if handle != 0 { "set" } else { "NULL" }));
        if status != 0 {
            continue;
        }
        lines.push(p.query("before set", handle));
        let s = p.cancel(handle, PREVIOUS);
        lines.push(format!("cancel unset: status 0x{s:08x} previous {}", p.previous()));
        let s = p.set(handle, -DUE_TIME, 0, PREVIOUS);
        lines.push(format!("set relative: status 0x{s:08x} previous {}", p.previous()));
        lines.push(p.query("while running", handle));
        lines.push(format!("wait at once: 0x{:08x}", p.wait_now(handle)));
        clock::pass(200);
        lines.push(format!("wait: 0x{:08x}", p.wait_now(handle)));
        lines.push(p.query("after it fired and was waited on", handle));
        let s = p.set(handle, -DUE_TIME, 0, PREVIOUS);
        lines.push(format!("set again: status 0x{s:08x} previous {}", p.previous()));
        lines.push(p.query("set again", handle));
        let s = p.cancel(handle, PREVIOUS);
        lines.push(format!("cancel running: status 0x{s:08x} previous {}", p.previous()));
        lines.push(p.query("after cancel", handle));
        clock::pass(250);
        lines.push(format!("wait after cancel (50 ms): 0x{:08x}", p.wait_now(handle)));
        p.set(handle, -100_000, 0, 0);
        clock::pass(100);
        lines.push(p.query("fired, not waited on", handle));
        let s = p.cancel(handle, PREVIOUS);
        lines.push(format!("cancel fired: status 0x{s:08x} previous {}", p.previous()));
        lines.push(p.query("fired then cancelled", handle));
        lines.push(format!("wait fired then cancelled: 0x{:08x}", p.wait_now(handle)));
        lines.push(format!("cancel with no out: status 0x{:08x}", p.cancel(handle, 0)));
        // A FILETIME long past: due at once.
        let s = p.set(handle, 116_444_736_000_000_000, 0, 0);
        lines.push(format!("set absolute past: status 0x{s:08x}"));
        lines.push(format!("wait absolute past: 0x{:08x}", p.wait_now(handle)));
        let s = p.set(handle, -500_000, 50, 0);
        lines.push(format!("set periodic: status 0x{s:08x}"));
        clock::pass(50);
        lines.push(format!("periodic wait 1: 0x{:08x}", p.wait_now(handle)));
        clock::pass(50);
        lines.push(format!("periodic wait 2: 0x{:08x}", p.wait_now(handle)));
        p.cancel(handle, 0);
        let (s, returned) = p.query_with(handle, 0, 15);
        lines.push(format!("query short: status 0x{s:08x} returned {returned}"));
        let (s, returned) = p.query_with(handle, 0, 24);
        lines.push(format!("query long: status 0x{s:08x} returned {returned}"));
        let (s, returned) = p.query_with(handle, 1, 16);
        lines.push(format!("query class 1: status 0x{s:08x} returned {returned}"));
        let s = p.nt("NtQueryTimer", &[u64::from(handle), 0, INFO, 16, 0]);
        lines.push(format!("query no length out: status 0x{s:08x}"));
        p.kernel32("CloseHandle", &[handle]);
    }
    let event = p.kernel32("CreateEventW", &[0, 1, 0, 0]);
    lines.push(format!("set on an event: 0x{:08x}", p.set(event, -10_000, 0, 0)));
    lines.push(format!("cancel on an event: 0x{:08x}", p.cancel(event, 0)));
    let (s, _) = p.query_with(event, 0, 16);
    lines.push(format!("query on an event: 0x{s:08x}"));
    lines.push(format!("set on a bad handle: 0x{:08x}", p.set(0x12_3458, -10_000, 0, 0)));
    lines
}

/// Windows' lines of the `timer` round.
fn windows_timer_round() -> Vec<String> {
    WINDOWS.lines().skip_while(|l| !l.starts_with("== timer")).skip(1).take_while(|l| !l.starts_with("exit ")).map(str::to_string).collect()
}

#[test]
fn native_timers_answer_as_on_windows() {
    let windows = windows_timer_round();
    assert!(windows.len() > 50, "the timer round: {windows:?}");
    for ptr in [8, 4] {
        clock::hold_uptime();
        // (Some time since the machine started, as on a runner.)
        clock::pass(60_000);
        let mut process = Process::new(ptr);
        let otw = timer_round(&mut process);
        for (i, (ours, theirs)) in otw.iter().zip(&windows).enumerate() {
            assert_eq!(ours, theirs, "line {i} ({ptr}-byte pointers)");
        }
        assert_eq!(otw.len(), windows.len(), "{ptr}-byte pointers");
    }
}

#[test]
fn a_fired_waitable_timer_stays_signalled_when_cancelled() {
    // CancelWaitableTimer is NtCancelTimer: the same rule.
    clock::hold_uptime();
    let mut p = Process::new(8);
    let timer = p.nt("CreateWaitableTimerW", &[0, 1, 0]);
    assert_ne!(timer, 0);
    // (Due in 10 ms.)
    p.memory.write_bytes(DUE as u32, &(-100_000i64).to_le_bytes()).unwrap();
    assert_eq!(p.nt("SetWaitableTimer", &[u64::from(timer), DUE, 0, 0, 0, 0]), 1);
    clock::pass(5);
    assert_eq!(p.nt("CancelWaitableTimer", &[u64::from(timer)]), 1);
    clock::pass(50);
    assert_eq!(p.wait_now(timer), 0x102, "not yet fired: stopped");
    assert_eq!(p.nt("SetWaitableTimer", &[u64::from(timer), DUE, 0, 0, 0, 0]), 1);
    clock::pass(15);
    assert_eq!(p.nt("CancelWaitableTimer", &[u64::from(timer)]), 1);
    assert_eq!(p.wait_now(timer), 0, "fired: still signalled");
}
