//! Timer-queue and thread-pool timers (#3039), as `scripts/windows-oracle/
//! timer3031.c` measured on Windows (`testdata/timer3031-windows.txt`):
//!
//! - Periodic timers whose callback outlasts the period call again on other
//!   worker threads while earlier callbacks still run, up to seven at once,
//!   for both `CreateTimerQueueTimer` and `SetThreadpoolTimer`.
//! - `WT_EXECUTEINTIMERTHREAD` (`0x20`) runs all such timers' callbacks on
//!   one dedicated timer thread, one after another, never two at once.
//! - Timers of the same due time call back in the reverse of the order they
//!   were made (`76543210`).
//! - `DeleteTimerQueueTimer` and `DeleteTimerQueueEx` (and `DeleteTimerQueue`)
//!   with `NULL` or an event answer `FALSE` (`0`) with `ERROR_IO_PENDING`
//!   (`997`) at once while a callback is under way, also from inside the
//!   callback, and set the event only once the last callback has returned.
//!
//! All time passes on the test clock (`clock::pass`); threads are stepped
//! deterministically without wall-clock sleeps.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeSet;

use super::*;
use crate::kernel::memory::FullRegisters;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::own_code::testing::Noting;
use crate::win32::{sync, Resume};

const WINDOWS: &str = include_str!("../testdata/timer3031-windows.txt");

const TIMER_ENTRY: u32 = 0x7000_0400;
const CALL_ENTRY: u32 = 0x7000_0410;
const WAIT_ENTRY: u32 = 0x7000_0420;
const WORKER_ENTRY: u32 = 0x7000_0430;
const SP: u32 = 0x6ad0_ff38;
const END: u64 = 0x7000_0010;
const INVALID_HANDLE: u64 = u64::MAX;

const WT_EXECUTELONGFUNCTION: u64 = 0x10;
const WT_EXECUTEINTIMERTHREAD: u64 = 0x20;

const CB_SIGNAL: u64 = 0x100;
const CB_ORDER: u64 = 0x200;
const CB_LATE: u64 = 0x300;
const CB_GATE: u64 = 0x400;

fn windows(line: &str) {
    assert!(WINDOWS.lines().any(|l| l == line), "missing oracle line: {line}");
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum At {
    New,
    Waits,
    /// In a callback: `(kind, param, finish_at_tick_or_none)`.
    In { kind: u64, param: u64, until: Option<u64> },
    Ended,
}

struct WorkerThread {
    id: u32,
    entry: &'static str,
    param: u32,
    at: At,
    resumed: (Option<Resume>, Option<FullRegisters>),
}

/// `Noting` giving each spawned thread its own guest thread id.
struct Mem {
    ctx: ApiContext,
    inner: Noting,
    spawned: Vec<(u32, u32, u32)>,
}

impl Mem {
    fn new(ctx: ApiContext, wide: bool) -> Self {
        let mut inner = Noting::new(wide);
        inner.suspends = true;
        Self { ctx, inner, spawned: Vec::new() }
    }
}

impl GuestMemory for Mem {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, data)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, data: &[u8]) -> Option<()> {
        self.inner.write_bytes_at(va, data)
    }
    fn ptr_size(&self) -> u32 {
        self.inner.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.inner.current_thread()
    }
    fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
        let id = self.ctx.new_thread_id(2);
        self.inner.threads.push((entry, param));
        self.inner.stacks.push(stack_size);
        self.spawned.push((id, entry, param));
        Some(id)
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.inner.waiting_threads()
    }
    fn suspend_thread(&mut self) -> bool {
        self.inner.suspend_thread()
    }
    fn registers(&mut self) -> Option<crate::win32::Registers> {
        self.inner.registers()
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        self.inner.full_registers()
    }
    fn request_resume(&mut self, resume: Resume) {
        self.inner.request_resume(resume);
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.inner.request_resume_full(registers);
    }
}

/// Deterministic stepper for guest threads and the test clock.
struct Harness {
    ctx: ApiContext,
    m: Mem,
    wide: bool,
    main: u32,
    threads: Vec<WorkerThread>,
    aside: Option<(u32, &'static str, Vec<u64>, Option<u64>)>,
    gate_open: bool,
    late_ms: u64,
    count: usize,
    running: usize,
    most: usize,
    thread_ids_seen: Vec<u32>,
    order: Vec<u64>,
}

impl Harness {
    fn new(wide: bool) -> Self {
        crate::win32::clock::hold_uptime();
        let entries = [
            (TIMER_THREAD.to_string(), TIMER_ENTRY),
            (POOL_CALL.to_string(), CALL_ENTRY),
            (WAIT_THREAD.to_string(), WAIT_ENTRY),
            (POOL_WORKER.to_string(), WORKER_ENTRY),
        ];
        let ctx = ApiContext { builtin: std::rc::Rc::new(entries.into_iter().collect()), ..ApiContext::default() };
        ctx.shared.borrow_mut().x64 = wide;
        let main = ctx.new_thread_id(1);
        ctx.shared.borrow_mut().main_thread = main;
        let mut m = Mem::new(ctx.clone(), wide);
        m.inner.thread = main;
        Self {
            ctx,
            m,
            wide,
            main,
            threads: Vec::new(),
            aside: None,
            gate_open: false,
            late_ms: 100,
            count: 0,
            running: 0,
            most: 0,
            thread_ids_seen: Vec::new(),
            order: Vec::new(),
        }
    }

    fn fn_addr(&self, offset: u64) -> u64 {
        if self.wide { 0x5_0000_0000 + offset } else { 0x0040_0000 + offset }
    }

    fn scratch(&self, offset: u64) -> u64 {
        if self.wide { 0x6_0000_0000 + offset } else { 0x0050_0000 + offset }
    }

    fn invalid_handle(&self) -> u64 {
        if self.wide { INVALID_HANDLE } else { u32::MAX.into() }
    }

    fn k32_on(&mut self, thread: u32, name: &str, args: &[u64]) -> u64 {
        let prev = self.m.inner.thread;
        self.m.inner.thread = thread;
        self.m.inner.others = self.live_threads_except(thread);
        let packed = Args::from_wide(args, self.wide);
        let import = ImportName::ByName(name.into());
        for _ in 0..10_000 {
            self.m.inner.suspended = false;
            let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &packed, 0)
                .unwrap_or_else(|| panic!("{name} not handled"));
            if self.m.inner.suspended && !self.waits(thread) {
                continue;
            }
            self.m.inner.thread = prev;
            return if self.wide { outcome.wide.unwrap_or(outcome.value.into()) } else { outcome.value.into() };
        }
        panic!("{name} never gets the CPU");
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.k32_on(self.main, name, args)
    }

    fn ntdll(&mut self, name: &str, args: &[u64]) -> u32 {
        let prev = self.m.inner.thread;
        self.m.inner.thread = self.main;
        self.m.inner.others = self.live_threads_except(self.main);
        let packed = Args::from_wide(args, self.wide);
        let import = ImportName::ByName(name.into());
        for _ in 0..10_000 {
            self.m.inner.suspended = false;
            let outcome = SystemCalls::call(&self.ctx, &mut self.m, "ntdll.dll", &import, &packed, 0)
                .unwrap_or_else(|| panic!("{name} not handled"));
            if self.m.inner.suspended && !self.waits(self.main) {
                continue;
            }
            self.m.inner.thread = prev;
            return outcome.value;
        }
        panic!("{name} never gets the CPU");
    }

    fn last_error(&mut self) -> u32 {
        self.k32("GetLastError", &[]) as u32
    }

    fn set_last_error(&mut self, code: u32) {
        self.k32("SetLastError", &[code.into()]);
    }

    fn event(&mut self, manual: bool) -> u32 {
        self.k32("CreateEventW", &[0, u64::from(manual), 0, 0]) as u32
    }

    fn wait_zero(&mut self, handle: u32) -> u32 {
        self.k32("WaitForSingleObject", &[handle.into(), 0]) as u32
    }

    fn create_timer(&mut self, queue: u64, cb_kind: u64, param: u64, due: u64, period: u64, flags: u64) -> u64 {
        let out = self.scratch(0);
        let ok = self.k32("CreateTimerQueueTimer", &[out, queue, self.fn_addr(cb_kind), param, due, period, flags]);
        assert_eq!(ok, 1);
        self.m.read_ptr_at(out).unwrap()
    }

    fn create_pool_timer(&mut self, cb_kind: u64, param: u64) -> u64 {
        let t = self.k32("CreateThreadpoolTimer", &[self.fn_addr(cb_kind), param, 0]);
        assert_ne!(t, 0);
        t
    }

    fn set_pool_timer(&mut self, timer: u64, due_ms: Option<u64>, period: u64) {
        let at = self.scratch(0x80);
        if let Some(ms) = due_ms {
            let rel = -10_000i64 * (ms as i64);
            self.m.write_u64_at(at, rel as u64).unwrap();
            self.k32("SetThreadpoolTimer", &[timer, at, period, 0]);
        } else {
            self.k32("SetThreadpoolTimer", &[timer, 0, 0, 0]);
        }
    }

    fn waits(&self, thread: u32) -> bool {
        self.ctx.shared.borrow().sync.waits_for_thread(thread)
    }

    fn live_threads_except(&self, except: u32) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .threads
            .iter()
            .filter(|t| t.at != At::Ended && t.id != except)
            .map(|t| t.id)
            .collect();
        if self.main != except {
            out.push(self.main);
        }
        out
    }

    /// Collect any newly spawned worker threads.
    fn collect_threads(&mut self) -> bool {
        let spawned = std::mem::take(&mut self.m.spawned);
        let added = !spawned.is_empty();
        for (id, entry_addr, param) in spawned {
            let entry = match entry_addr {
                TIMER_ENTRY => TIMER_THREAD,
                WAIT_ENTRY => WAIT_THREAD,
                CALL_ENTRY => POOL_CALL,
                WORKER_ENTRY => POOL_WORKER,
                other => panic!("unexpected thread entry {other:#x}"),
            };
            self.threads.push(WorkerThread { id, entry, param, at: At::New, resumed: (None, None) });
        }
        added
    }

    fn now(&self) -> u64 {
        self.ctx.shared.borrow().ticks()
    }

    fn step_thread(&mut self, idx: usize) -> bool {
        let now = self.now();
        let (id, entry, param, at) = {
            let t = &self.threads[idx];
            (t.id, t.entry, t.param, t.at.clone())
        };
        match at {
            At::Ended => return false,
            At::In { kind, until, .. } => {
                if kind == CB_GATE && !self.gate_open {
                    return false;
                }
                if until.is_some_and(|u| now < u) {
                    return false;
                }
                self.running -= 1;
                (self.m.inner.resumed, self.m.inner.resumed_full) = std::mem::take(&mut self.threads[idx].resumed);
                self.m.inner.returned(0);
            }
            At::New => self.m.inner.at_entry(SP, END),
            At::Waits => {
                if !sync::can_go(&self.ctx, &mut self.m, id, now, true) {
                    return false;
                }
                sync::runs_again(&self.ctx, id);
                self.m.inner.at_entry(SP, END);
            }
        }
        self.m.inner.thread = id;
        self.m.inner.others = self.live_threads_except(id);
        self.m.inner.resumed = None;
        self.m.inner.resumed_full = None;
        crate::win32::nt::call(&self.ctx, &mut self.m, entry, &[param.into()]).expect("worker entry");
        let next = if self.waits(id) {
            At::Waits
        } else {
            self.landed(id)
        };
        self.threads[idx].resumed = (self.m.inner.resumed.take(), self.m.inner.resumed_full.take());
        self.threads[idx].at = next.clone();
        self.m.inner.thread = self.main;
        if next == At::Ended {
            sync::thread_exited(&self.ctx, id, 0);
        }
        true
    }

    fn landed(&mut self, id: u32) -> At {
        let (to, args) = if self.wide {
            let full = self.m.inner.resumed_full.clone().expect("resumed_full");
            (full.rip, [full.gpr[1], full.gpr[2], full.gpr[8]])
        } else {
            let r = self.m.inner.resumed.expect("resumed");
            let a0 = self.m.read_u32(r.esp + 4).unwrap_or(0) as u64;
            let a1 = self.m.read_u32(r.esp + 8).unwrap_or(0) as u64;
            let a2 = self.m.read_u32(r.esp + 12).unwrap_or(0) as u64;
            (r.eip as u64, [a0, a1, a2])
        };
        if to == END {
            return At::Ended;
        }
        let kind = to - self.fn_addr(0);
        // PoolTimer passes `(instance, context, timer)`; QueueTimer passes `(parameter, TRUE)`.
        let is_pool = self.ctx.shared.borrow().timer_queues.pool.instances.contains_key(&(args[0] as u32));
        let param = if is_pool { args[1] } else { args[0] };
        self.count += 1;
        self.running += 1;
        self.most = self.most.max(self.running);
        self.thread_ids_seen.push(id);
        if kind == CB_ORDER {
            self.order.push(param);
        }
        let until = (kind == CB_LATE).then(|| self.now() + self.late_ms);
        At::In { kind, param, until }
    }

    fn start_aside(&mut self, name: &'static str, args: &[u64]) {
        assert!(self.aside.is_none());
        let id = self.ctx.new_thread_id(2);
        self.aside = Some((id, name, args.to_vec(), None));
        self.settle();
    }

    fn step_aside(&mut self) -> bool {
        let Some((id, name, args, Some(_))) = &self.aside else {
            let Some((id, name, args, None)) = self.aside.clone() else { return false };
            let now = self.now();
            if self.waits(id) && !sync::can_go(&self.ctx, &mut self.m, id, now, true) {
                return false;
            }
            sync::runs_again(&self.ctx, id);
            let ret = self.k32_on(id, name, &args);
            if !self.waits(id) {
                self.aside = Some((id, name, args, Some(ret)));
            }
            return true;
        };
        let _ = (id, name, args);
        false
    }

    fn aside_result(&mut self) -> Option<u64> {
        match self.aside {
            Some((_, _, _, Some(ret))) => {
                self.aside = None;
                Some(ret)
            }
            _ => None,
        }
    }

    fn settle(&mut self) {
        for _ in 0..2000 {
            let mut moved = self.collect_threads();
            for idx in 0..self.threads.len() {
                if self.step_thread(idx) {
                    moved = true;
                    self.collect_threads();
                }
            }
            if self.step_aside() {
                moved = true;
                self.collect_threads();
            }
            if !moved {
                return;
            }
        }
        panic!("threads never settled");
    }

    fn advance(&mut self, ms: u64) {
        for _ in 0..ms {
            crate::win32::clock::pass(1);
            self.settle();
        }
    }

    fn reset_stats(&mut self) {
        self.count = 0;
        self.most = 0;
        self.thread_ids_seen.clear();
        self.order.clear();
    }

    fn distinct_threads(&self) -> usize {
        self.thread_ids_seen.iter().copied().collect::<BTreeSet<_>>().len()
    }
}

fn both_widths(f: impl Fn(bool)) {
    for wide in [true, false] {
        f(wide);
    }
}

// ── 1. Callback longer than period (`late`) ──

#[test]
fn periodic_queue_timer_with_slow_callback_overlaps_up_to_cap_and_waits_on_delete() {
    both_widths(|wide| {
        for flags in [0, WT_EXECUTELONGFUNCTION] {
            let mut h = Harness::new(wide);
            let inv = h.invalid_handle();
            let timer = h.create_timer(0, CB_LATE, 0, 0, 20, flags);
            h.settle();
            for _ in 0..50 {
                h.advance(20);
            }
            assert!(
                (40..=51).contains(&h.count),
                "wide={wide} flags={flags:#x}: expected ~40..51 calls in 1s, got {}",
                h.count
            );
            assert!(
                (5..=7).contains(&h.most),
                "wide={wide} flags={flags:#x}: expected 5..=7 concurrent callbacks, got {}",
                h.most
            );
            assert!(h.running > 0, "callbacks still running at 1s");

            h.start_aside("DeleteTimerQueueTimer", &[0, timer, inv]);
            assert_eq!(h.aside_result(), None, "INVALID_HANDLE_VALUE waits for running callbacks");
            for _ in 0..10 {
                h.advance(20);
            }
            assert_eq!(h.aside_result(), Some(1));
            assert_eq!(h.running, 0, "running-after-delete=0");
        }
    });
    windows("late flags=10 most-at-once=7 running-after-delete=0");
}

#[test]
fn periodic_timer_concurrency_is_bounded_at_seven_even_for_very_long_callbacks() {
    both_widths(|wide| {
        let mut h = Harness::new(wide);
        h.late_ms = 500;
        let inv = h.invalid_handle();
        let timer = h.create_timer(0, CB_LATE, 0, 0, 10, 0);
        h.settle();
        h.advance(300);
        assert_eq!(h.most, 7, "wide={wide}: capped at 7 concurrent callbacks");
        assert!(h.threads.len() <= 8, "wide={wide}: bounded worker threads, got {}", h.threads.len());
        h.start_aside("DeleteTimerQueueTimer", &[0, timer, inv]);
        h.advance(550);
        assert_eq!(h.aside_result(), Some(1));
        assert_eq!(h.running, 0);
    });
}

#[test]
fn periodic_threadpool_timer_with_slow_callback_overlaps_seven_at_once() {
    both_widths(|wide| {
        let mut h = Harness::new(wide);
        h.late_ms = 140;
        let pool = h.create_pool_timer(CB_LATE, 0x42);
        h.set_pool_timer(pool, Some(0), 20);
        h.settle();
        for _ in 0..50 {
            h.advance(20);
        }
        assert!((40..=51).contains(&h.count), "wide={wide}: got {} calls", h.count);
        assert_eq!(h.most, 7, "wide={wide}: pool timer caps at 7 concurrent callbacks");
        assert!(h.running > 0);

        h.set_pool_timer(pool, None, 0);
        h.start_aside("WaitForThreadpoolTimerCallbacks", &[pool, 1]);
        assert_eq!(h.aside_result(), None, "waits for all 7 in-flight callbacks");
        h.advance(200);
        assert_eq!(h.aside_result(), Some(0));
        assert_eq!(h.running, 0, "running-after-wait=0");
        h.k32("CloseThreadpoolTimer", &[pool]);
    });
    windows("late pool most-at-once=7 running-after-wait=0");
}

// ── 2. `WT_EXECUTEINTIMERTHREAD` (`0x20`) ──

#[test]
fn execute_in_timer_thread_runs_all_timers_serially_on_one_dedicated_thread() {
    both_widths(|wide| {
        let mut h = Harness::new(wide);
        let inv = h.invalid_handle();

        // 20 one-shot WT_EXECUTEINTIMERTHREAD timers one after another: 1 thread.
        for _ in 0..20 {
            let t = h.create_timer(0, CB_SIGNAL, 0, 10, 0, WT_EXECUTEINTIMERTHREAD);
            h.settle();
            h.advance(11);
            assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, t, inv]), 1);
        }
        assert_eq!((h.count, h.distinct_threads()), (20, 1));
        let timer_thread_id = h.thread_ids_seen[0];

        // Default timers use a different thread, never the timer thread.
        h.reset_stats();
        let def = h.create_timer(0, CB_SIGNAL, 0, 10, 0, 0);
        h.settle();
        h.advance(11);
        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, def, inv]), 1);
        assert_ne!(h.thread_ids_seen[0], timer_thread_id);

        // Two slow WT_EXECUTEINTIMERTHREAD timers due at the same time:
        // strictly one after another on `timer_thread_id`, never two at once.
        h.reset_stats();
        let a = h.create_timer(0, CB_LATE, 1, 0, 0, WT_EXECUTEINTIMERTHREAD);
        let b = h.create_timer(0, CB_LATE, 2, 0, 0, WT_EXECUTEINTIMERTHREAD);
        h.settle();
        assert_eq!(h.running, 1, "only one runs at a time");
        h.advance(50);
        assert_eq!(h.running, 1, "second waits for first");
        h.advance(50);
        assert_eq!((h.count, h.running, h.most), (2, 1, 1));
        h.advance(100);
        assert_eq!((h.count, h.running, h.most, h.distinct_threads()), (2, 0, 1, 1));
        assert_eq!(h.thread_ids_seen[0], timer_thread_id);
        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, a, inv]), 1);
        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, b, inv]), 1);

        // Periodic WT_EXECUTEINTIMERTHREAD with period 20 ms and 100 ms callback:
        // 1 at a time, 10 calls in 1000 ms.
        h.reset_stats();
        let p = h.create_timer(0, CB_LATE, 0, 0, 20, WT_EXECUTEINTIMERTHREAD);
        h.settle();
        for _ in 0..50 {
            h.advance(20);
        }
        assert_eq!(h.most, 1);
        assert!((9..=11).contains(&h.count), "expected ~10 serial calls, got {}", h.count);
        h.start_aside("DeleteTimerQueueTimer", &[0, p, inv]);
        h.advance(100);
        assert_eq!(h.aside_result(), Some(1));
        assert_eq!(h.running, 0);
    });
    windows("ids intimer calls=20 distinct=1");
    windows("late flags=20 most-at-once=1 running-after-delete=0");
}

#[test]
fn execute_in_timer_thread_supports_only_once_change_and_clean_process_exit() {
    both_widths(|wide| {
        let mut h = Harness::new(wide);
        let inv = h.invalid_handle();

        // WT_EXECUTEINTIMERTHREAD | WT_EXECUTEONLYONCE fires once despite period.
        let once = h.create_timer(0, CB_SIGNAL, 0, 0, 10, WT_EXECUTEINTIMERTHREAD | EXECUTE_ONLY_ONCE);
        h.settle();
        h.advance(50);
        assert_eq!(h.count, 1);
        // ChangeTimerQueueTimer on a fired one-shot timer is TRUE and does nothing.
        assert_eq!(h.k32("ChangeTimerQueueTimer", &[0, once, 5, 10]), 1);
        h.advance(30);
        assert_eq!(h.count, 1);
        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, once, inv]), 1);

        // ChangeTimerQueueTimer on a waiting WT_EXECUTEINTIMERTHREAD timer updates due time.
        let waiting = h.create_timer(0, CB_SIGNAL, 0, 60_000, 0, WT_EXECUTEINTIMERTHREAD);
        h.settle();
        assert_eq!(h.count, 1);
        assert_eq!(h.k32("ChangeTimerQueueTimer", &[0, waiting, 5, 0]), 1);
        h.advance(7);
        assert_eq!(h.count, 2);
        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, waiting, inv]), 1);

        // Idle helper threads (`InTimer` and `OverlapWatcher`) dismiss cleanly on process exit.
        let per = h.create_timer(0, CB_LATE, 0, 0, 20, 0);
        h.settle();
        h.advance(25);
        h.start_aside("DeleteTimerQueueTimer", &[0, per, inv]);
        h.advance(150);
        assert_eq!(h.aside_result(), Some(1));

        h.m.inner.thread = h.main;
        h.m.inner.others = h.live_threads_except(h.main);
        assert!(!gone_before(&h.ctx, &mut h.m), "waits for idle helper/kept threads to exit");
        h.settle();
        h.m.inner.thread = h.main;
        h.m.inner.others = h.live_threads_except(h.main);
        if !gone_before(&h.ctx, &mut h.m) {
            h.settle();
            h.m.inner.thread = h.main;
            h.m.inner.others = h.live_threads_except(h.main);
            assert!(gone_before(&h.ctx, &mut h.m));
        }
        assert!(h.live_threads_except(h.main).is_empty());
    });
}

// ── 3. Timers of the same due time (`order`) ──

#[test]
fn timers_due_together_call_back_in_reverse_creation_order_and_staggered_by_due_time() {
    both_widths(|wide| {
        for flags in [0, WT_EXECUTEINTIMERTHREAD] {
            for backwards in [false, true] {
                let mut h = Harness::new(wide);
                let inv = h.invalid_handle();
                for _ in 0..20 {
                    h.reset_stats();
                    let mut timers = Vec::new();
                    for i in 0..8u64 {
                        let due = if backwards { 90 - 10 * i } else { 50 };
                        timers.push(h.create_timer(0, CB_ORDER, i, due, 0, flags));
                    }
                    h.settle();
                    for _ in 0..10 {
                        h.advance(10);
                    }
                    assert_eq!(
                        h.order,
                        vec![7, 6, 5, 4, 3, 2, 1, 0],
                        "wide={wide} flags={flags:#x} backwards={backwards}"
                    );
                    if flags == WT_EXECUTEINTIMERTHREAD {
                        assert_eq!(h.most, 1);
                        assert_eq!(h.distinct_threads(), 1);
                    }
                    for t in timers {
                        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, t, inv]), 1);
                    }
                }
            }
        }
    });
    windows("order flags=0 backwards=0 in-order=0/20 together=0/20 last=76543210");
    windows("order flags=20 backwards=0 in-order=0/20 together=0/20 one-thread=20/20 last=76543210");
    windows("order flags=20 backwards=1 in-order=20/20 together=0/20 one-thread=20/20 last=76543210");
}

// ── 4. `DeleteTimerQueueTimer` & `DeleteTimerQueueEx` (`change` & `queue`) ──

#[test]
fn deleting_fired_waiting_and_running_timers_matches_windows_and_sets_error_io_pending() {
    both_widths(|wide| {
        let mut h = Harness::new(wide);
        let inv = h.invalid_handle();

        // One-shot timer that has fired: ChangeTimerQueueTimer is TRUE and does nothing.
        let t = h.create_timer(0, CB_SIGNAL, 0, 0, 0, 0);
        h.settle();
        assert_eq!(h.count, 1);
        h.set_last_error(0);
        assert_eq!(h.k32("ChangeTimerQueueTimer", &[0, t, 10, 0]), 1);
        assert_eq!(h.last_error(), 0);
        h.advance(50);
        assert_eq!(h.count, 1, "fires=0");
        assert_eq!(h.k32("ChangeTimerQueueTimer", &[0, t, 10, 10]), 1);
        h.advance(50);
        assert_eq!(h.count, 1, "with-period fires=0");
        h.set_last_error(0);
        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, t, 0]), 1);
        assert_eq!(h.last_error(), 0);

        for kind in ["null", "event", "invalid"] {
            let ev = h.event(true);
            let with = match kind {
                "null" => 0,
                "event" => ev.into(),
                _ => inv,
            };

            // Fired timer: TRUE, error=0, event signaled immediately if given.
            let fired = h.create_timer(0, CB_SIGNAL, 0, 0, 0, 0);
            h.settle();
            h.set_last_error(0);
            assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, fired, with]), 1, "fired {kind}");
            assert_eq!(h.last_error(), 0, "fired {kind} error");
            assert_eq!(h.wait_zero(ev), if kind == "event" { 0 } else { WAIT_TIMEOUT });
            h.k32("ResetEvent", &[ev.into()]);

            // Waiting timer: TRUE, error=0, does not block, event signaled immediately.
            let waiting = h.create_timer(0, CB_SIGNAL, 0, 60_000, 0, 0);
            h.settle();
            h.set_last_error(0);
            assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, waiting, with]), 1, "waiting {kind}");
            assert!(!h.waits(h.main), "waiting {kind} does not block");
            assert_eq!(h.last_error(), 0, "waiting {kind} error");
            assert_eq!(h.wait_zero(ev), if kind == "event" { 0 } else { WAIT_TIMEOUT });
            h.k32("ResetEvent", &[ev.into()]);

            // Running timer (with NULL or event): FALSE with ERROR_IO_PENDING (997),
            // event signaled only once callback returns.
            if kind != "invalid" {
                h.gate_open = false;
                let running = h.create_timer(0, CB_GATE, 0, 0, 0, 0);
                h.settle();
                assert_eq!(h.running, 1);
                h.set_last_error(0);
                assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, running, with]), 0, "running {kind}");
                assert!(!h.waits(h.main), "running {kind} returns at once");
                assert_eq!(h.last_error(), 997, "running {kind} ERROR_IO_PENDING");
                assert_eq!(h.wait_zero(ev), WAIT_TIMEOUT, "event not signaled while callback runs");
                h.gate_open = true;
                h.settle();
                assert_eq!(h.wait_zero(ev), if kind == "event" { 0 } else { WAIT_TIMEOUT });
            }
        }

        // RtlDeleteTimer maps FALSE + ERROR_IO_PENDING to STATUS_PENDING (0x103).
        h.gate_open = false;
        let rt = h.create_timer(0, CB_GATE, 0, 0, 0, 0);
        h.settle();
        assert_eq!(h.ntdll("RtlDeleteTimer", &[0, rt, 0]), 0x103);
        h.gate_open = true;
        h.settle();
    });
    windows("change fired one-shot ok=1 error=0 fires=0 with-period ok=1 fires=0");
    windows("delete fired with=null ok=1 error=0");
    windows("delete fired with=null ok=1 error=0 event=102");
    windows("delete waiting with=null ok=1 error=0 event=102");
    windows("delete running with=null ok=0 error=997 event=102 then=102");
    windows("delete fired with=event ok=1 error=0 event=0");
    windows("delete waiting with=event ok=1 error=0 event=0");
    windows("delete running with=event ok=0 error=997 event=102 then=0");
    windows("delete fired with=invalid ok=1 error=0 event=102");
    windows("delete waiting with=invalid ok=1 error=0 event=102");
}

#[test]
fn deleting_inside_callback_answers_io_pending_for_null_and_event_and_avoids_self_deadlock_for_invalid() {
    both_widths(|wide| {
        for flags in [0, WT_EXECUTEINTIMERTHREAD] {
            for kind in ["null", "event", "invalid"] {
                let mut h = Harness::new(wide);
                let inv = h.invalid_handle();
                let ev = h.event(true);
                let with = match kind {
                    "null" => 0,
                    "event" => ev.into(),
                    _ => inv,
                };
                h.gate_open = false;
                let timer = h.create_timer(0, CB_GATE, 0, 0, 0, flags);
                h.settle();
                let cb_thread = *h.thread_ids_seen.last().expect("callback running");

                h.k32_on(cb_thread, "SetLastError", &[0]);
                let ok = h.k32_on(cb_thread, "DeleteTimerQueueTimer", &[0, timer, with]);
                let err = h.k32_on(cb_thread, "GetLastError", &[]) as u32;
                assert!(!h.waits(cb_thread), "flags={flags:#x} {kind}: must not self-deadlock");
                if kind == "invalid" {
                    assert_eq!((ok, err), (1, 0), "flags={flags:#x} invalid");
                } else {
                    assert_eq!((ok, err), (0, 997), "flags={flags:#x} {kind}");
                    assert_eq!(h.wait_zero(ev), WAIT_TIMEOUT, "not signaled before callback returns");
                }

                h.gate_open = true;
                h.settle();
                assert_eq!(h.running, 0);
                assert_eq!(h.wait_zero(ev), if kind == "event" { 0 } else { WAIT_TIMEOUT });

                // Subsequent timers still run cleanly on the thread.
                let next = h.create_timer(0, CB_SIGNAL, 0, 0, 0, flags);
                h.settle();
                assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, next, inv]), 1);
            }
        }
    });
    windows("delete inside with=null ok=0 error=997 event=102");
    windows("delete inside with=null came-back=1 event-after=102");
    windows("delete inside with=event ok=0 error=997 event=102");
    windows("delete inside with=event came-back=1 event-after=0");
}

#[test]
fn deleting_timer_with_overlapping_callbacks_signals_event_only_when_last_callback_returns() {
    both_widths(|wide| {
        let mut h = Harness::new(wide);
        let ev = h.event(true);
        let timer = h.create_timer(0, CB_LATE, 0, 0, 20, 0);
        h.settle();
        h.advance(21);
        h.advance(20);
        assert_eq!(h.running, 3, "three overlapping callbacks in flight");

        h.set_last_error(0);
        assert_eq!(h.k32("DeleteTimerQueueTimer", &[0, timer, ev.into()]), 0);
        assert_eq!(h.last_error(), 997);
        assert_eq!(h.wait_zero(ev), WAIT_TIMEOUT);

        // First callback finishes at t=100; two still running -> event still unsignaled!
        h.advance(59);
        assert_eq!(h.running, 2);
        assert_eq!(h.wait_zero(ev), WAIT_TIMEOUT, "still two callbacks running");

        // Second finishes at t=121; one still running -> event still unsignaled!
        h.advance(21);
        assert_eq!(h.running, 1);
        assert_eq!(h.wait_zero(ev), WAIT_TIMEOUT, "still one callback running");

        // Third finishes at t=141 -> event signaled now!
        h.advance(20);
        assert_eq!(h.running, 0);
        assert_eq!(h.wait_zero(ev), 0, "signaled once last callback returned");
    });
}

#[test]
fn delete_timer_queue_ex_returns_at_once_with_io_pending_for_null_or_event_and_waits_for_invalid() {
    both_widths(|wide| {
        let mut h = Harness::new(wide);
        let inv = h.invalid_handle();

        // Idle queue: returns TRUE immediately and signals event at once.
        let idle_q = h.k32("CreateTimerQueue", &[]);
        let _w = h.create_timer(idle_q, CB_SIGNAL, 0, 60_000, 0, 0);
        let idle_ev = h.event(true);
        h.set_last_error(0);
        assert_eq!(h.k32("DeleteTimerQueueEx", &[idle_q, idle_ev.into()]), 1);
        assert_eq!(h.last_error(), 0);
        assert_eq!(h.wait_zero(idle_ev), 0);

        // Running queue with NULL (`DeleteTimerQueue` and `DeleteTimerQueueEx(..., 0)`) and event.
        for mode in ["plain", "null", "event"] {
            let q = h.k32("CreateTimerQueue", &[]);
            let ev = h.event(true);
            h.gate_open = false;
            let _a = h.create_timer(q, CB_GATE, 0, 0, 0, 0);
            let _b = h.create_timer(q, CB_GATE, 0, 0, 0, WT_EXECUTEINTIMERTHREAD);
            let _c = h.create_timer(q, CB_SIGNAL, 0, 60_000, 0, 0);
            h.settle();
            assert_eq!(h.running, 2);

            h.set_last_error(0);
            let ok = match mode {
                "plain" => h.k32("DeleteTimerQueue", &[q]),
                "null" => h.k32("DeleteTimerQueueEx", &[q, 0]),
                _ => h.k32("DeleteTimerQueueEx", &[q, ev.into()]),
            };
            assert!(!h.waits(h.main), "{mode}: must return at once without blocking");
            assert_eq!(ok, 0, "{mode}: FALSE");
            assert_eq!(h.last_error(), 997, "{mode}: ERROR_IO_PENDING");
            assert_eq!(h.wait_zero(ev), WAIT_TIMEOUT, "{mode}: event not signaled while callbacks run");
            assert_eq!(h.k32("DeleteTimerQueue", &[q]), 0, "{mode}: queue handle already gone");
            assert_eq!(h.last_error(), ERROR_INVALID_HANDLE);

            h.gate_open = true;
            h.settle();
            assert_eq!(h.running, 0);
            assert_eq!(h.wait_zero(ev), if mode == "event" { 0 } else { WAIT_TIMEOUT });
        }

        // Running queue with INVALID_HANDLE_VALUE: waits until all running callbacks finish, returns TRUE.
        let q = h.k32("CreateTimerQueue", &[]);
        h.gate_open = false;
        let _a = h.create_timer(q, CB_GATE, 0, 0, 0, 0);
        let _b = h.create_timer(q, CB_GATE, 0, 0, 0, WT_EXECUTEINTIMERTHREAD);
        h.settle();
        h.start_aside("DeleteTimerQueueEx", &[q, inv]);
        assert_eq!(h.aside_result(), None, "waits while callbacks run");
        h.gate_open = true;
        h.settle();
        assert_eq!(h.aside_result(), Some(1));
    });
    windows("queue running with=null ok=0 error=997 event=102 then=102");
    windows("queue running with=event ok=0 error=997 event=102 then=0");
}
