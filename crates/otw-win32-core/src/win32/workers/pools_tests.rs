//! A program's own thread pools and cleanup groups (#2834):
//! `scripts/windows-oracle/pool2834.c` replayed in a 32-bit and a 64-bit
//! process, line for line against what Windows printed.
//!
//! The pool's threads are stepped here one after another: each goes from
//! one place it waits (OTW's waits, or the probe's gate in a callback) to
//! the next, until none can go on. Nothing depends on the clock: a timer
//! is due at once or in a minute.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::pools::{step, Step};
use super::*;
use crate::kernel::memory::FullRegisters;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::own_code::testing::Noting;
use crate::win32::Resume;

const WINDOWS: &str = include_str!("../testdata/pool2834-windows.txt");

const TIMER_ENTRY: u32 = 0x7000_0400;
const CALL_ENTRY: u32 = 0x7000_0410;
const WORKER_ENTRY: u32 = 0x7000_0430;
const SP: u32 = 0x6ad0_ff38;
const END: u64 = 0x7000_0010;
const DEAD: u32 = 0xdead;
/// The callbacks (above 4 GiB in a 64-bit process), by kind.
const WORK: u64 = 0x100;
const SIMPLE: u64 = 0x200;
const TIMER: u64 = 0x300;
const WAIT: u64 = 0x400;
const IO: u64 = 0x500;
/// The cancel callback, called from inside OTW (under 4 GiB: `Noting`
/// notes no other).
const CANCEL: u64 = 0x0041_0600;
/// The contexts: the probe's strings, by their place here.
const NAMES: &[&str] =
    &["null", "a", "b", "s", "H", "A", "S", "t", "T", "w", "l", "n", "h", "k", "m", "g", "idle", "one", "two", "simple", "closed", "far", "due", "wait", "again", "ctx", "io", "empty"];

/// What the windows line of `case` says after it.
fn windows(case: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(case)?.strip_prefix(' ')).unwrap_or_else(|| panic!("no line {case}"))
}

/// Where a thread of the pool's is.
#[derive(Clone, Debug, PartialEq)]
enum At {
    /// At its entry, not yet run.
    New,
    /// Off the CPU in OTW.
    Waits,
    /// In the callback of this name.
    In(String),
    Ended,
}

struct Thread {
    id: u32,
    entry: &'static str,
    param: u32,
    at: At,
    resumed: (Option<Resume>, Option<FullRegisters>),
}

/// A callback environment.
#[derive(Clone, Copy, Default)]
struct Given {
    version: Option<u32>,
    pool: u64,
    group: u64,
    cancel: bool,
    library: u64,
    priority: Option<u32>,
}

struct World {
    ctx: ApiContext,
    m: Noting,
    wide: bool,
    main: u32,
    threads: Vec<Thread>,
    /// A call made on a thread of its own that has not come back.
    aside: Option<(u32, &'static str, Vec<u64>)>,
    gate: bool,
    log: Vec<String>,
    most: usize,
    calls: usize,
    /// The thread the last callback ran on.
    last: u32,
}

impl World {
    fn new(wide: bool) -> Self {
        let entries = [(TIMER_THREAD.to_string(), TIMER_ENTRY), (POOL_CALL.to_string(), CALL_ENTRY), (POOL_WORKER.to_string(), WORKER_ENTRY)];
        let ctx = ApiContext { builtin: std::rc::Rc::new(entries.into_iter().collect()), ..ApiContext::default() };
        ctx.shared.borrow_mut().x64 = wide;
        let mut m = Noting::new(wide);
        m.suspends = true;
        m.thread = ctx.new_thread_id(1);
        let main = m.thread;
        Self { ctx, m, wide, main, threads: Vec::new(), aside: None, gate: false, log: Vec::new(), most: 0, calls: 0, last: 0 }
    }

    /// Something of the program's: above 4 GiB in a 64-bit process.
    fn place(&self, at: u64) -> u64 {
        if self.wide { 0x5_0000_0000 + at } else { 0x40_0000 + at }
    }

    fn name(name: &str) -> u64 {
        NAMES.iter().position(|&n| n == name).unwrap_or_else(|| panic!("{name}")) as u64
    }

    fn context(&self, name: &str) -> u64 {
        if name == "null" { 0 } else { self.place(0x1000 + 0x10 * Self::name(name)) }
    }

    fn named(&self, context: u64) -> &'static str {
        if context == 0 { "null" } else { NAMES[((context - self.place(0x1000)) / 0x10) as usize] }
    }

    /// KERNEL32's `name`, as the running thread's import calls it.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = Args::from_wide(args, self.wide);
        let import = ImportName::ByName(name.into());
        for _ in 0..10_000 {
            self.m.suspended = false;
            let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
            // (Off the CPU without a wait: its time was up, and the runner
            // makes the call again.)
            if self.m.suspended && !self.waits(self.m.thread) {
                continue;
            }
            self.cancels();
            return if self.wide { outcome.wide.unwrap_or(outcome.value.into()) } else { outcome.value.into() };
        }
        panic!("{name} never gets the CPU");
    }

    fn waits(&self, thread: u32) -> bool {
        self.ctx.shared.borrow().sync.waits_for_thread(thread)
    }

    /// The cancel callbacks just called.
    fn cancels(&mut self) {
        for (function, args) in std::mem::take(&mut self.m.calls) {
            assert_eq!(u64::from(function), CANCEL, "only a cancel callback is called from inside OTW");
            let thread = if self.m.thread == self.main { "caller" } else { "other" };
            self.log.push(format!("cancel({},{},{thread})", self.named(args[0]), self.named(args[1])));
        }
    }

    /// A call of the main thread's that may wait, until it is back.
    fn wait_for(&mut self, name: &str, args: &[u64]) {
        for _ in 0..100 {
            self.call(name, args);
            if !self.waits(self.main) {
                return;
            }
            self.settle();
        }
        panic!("{name} never comes back");
    }

    /// A call on a thread of its own.
    fn aside(&mut self, name: &'static str, args: &[u64]) {
        assert!(self.aside.is_none());
        self.aside = Some((self.ctx.new_thread_id(2), name, args.to_vec()));
        self.settle();
    }

    /// The call aside is made (again): whether it came back.
    fn aside_goes_on(&mut self) -> bool {
        let Some((thread, name, args)) = self.aside.clone() else { return false };
        self.m.thread = thread;
        self.call(name, &args);
        self.m.thread = self.main;
        if self.waits(thread) {
            return false;
        }
        self.log.push("back".into());
        self.aside = None;
        true
    }

    /// The threads the pool made since the last look.
    fn made(&mut self) -> usize {
        let mut new: Vec<(&'static str, u32)> = {
            let shared = self.ctx.shared.borrow();
            let starts = shared.sync.starts.values().filter_map(|&(start, param)| match start {
                CALL_ENTRY => Some((POOL_CALL, param as u32)),
                WORKER_ENTRY => Some((POOL_WORKER, param as u32)),
                _ => None,
            });
            let timers = self.m.threads.iter().filter(|(entry, _)| *entry == TIMER_ENTRY).map(|&(_, block)| (TIMER_THREAD, block));
            starts.chain(timers).filter(|&(entry, param)| !self.threads.iter().any(|t| t.entry == entry && t.param == param)).collect()
        };
        new.sort_unstable();
        for &(entry, param) in &new {
            let id = self.ctx.new_thread_id(2);
            self.threads.push(Thread { id, entry, param, at: At::New, resumed: (None, None) });
        }
        new.len()
    }

    /// Thread `index` goes on to the next place it waits at: whether that
    /// was anywhere new.
    fn goes_on(&mut self, index: usize) -> bool {
        let (id, entry, param, at) = {
            let thread = &self.threads[index];
            (thread.id, thread.entry, thread.param, thread.at.clone())
        };
        match &at {
            At::Ended => return false,
            At::In(name) if name.starts_with(char::is_uppercase) && !self.gate => return false,
            At::In(name) => {
                self.log.push(format!("{name}."));
                (self.m.resumed, self.m.resumed_full) = std::mem::take(&mut self.threads[index].resumed);
                self.m.returned(0);
            }
            At::New | At::Waits => self.m.at_entry(SP, END),
        }
        self.m.thread = id;
        self.m.resumed = None;
        self.m.resumed_full = None;
        crate::win32::nt::call(&self.ctx, &mut self.m, entry, &[param.into()]).expect("a thread of the pool's");
        assert!(self.m.calls.is_empty(), "no callback is called from inside OTW");
        let next = if self.waits(id) { At::Waits } else { self.landed() };
        self.threads[index].resumed = (self.m.resumed.take(), self.m.resumed_full.take());
        self.threads[index].at = next.clone();
        self.m.thread = self.main;
        next != At::Waits || !matches!(at, At::Waits)
    }

    /// Where the running thread was sent: into a callback, or its end.
    fn landed(&mut self) -> At {
        let (to, args) = if self.wide {
            let full = self.m.resumed_full.clone().expect("the thread goes on");
            (full.rip, [full.gpr[1], full.gpr[2], full.gpr[8], full.gpr[9]])
        } else {
            let resume = self.m.resumed.expect("the thread goes on");
            let mut args = [0; 4];
            for (i, arg) in args.iter_mut().enumerate() {
                *arg = self.m.read_u32(resume.esp + 4 + 4 * i as u32).unwrap_or(0).into();
            }
            (u64::from(resume.eip), args)
        };
        if to == END {
            return At::Ended;
        }
        let kind = to - self.place(0);
        assert!([WORK, SIMPLE, TIMER, WAIT, IO].contains(&kind), "went to {to:#x}");
        let mut name = self.named(args[1]).to_string();
        assert!(self.ctx.shared.borrow().timer_queues.pool.instances.contains_key(&(args[0] as u32)), "{name}: an instance");
        if kind == WAIT {
            name += &(args[3] as u32).to_string();
        }
        self.log.push(format!("{name}1"));
        self.calls += 1;
        self.last = self.m.thread;
        let running = self.threads.iter().filter(|t| t.id != self.m.thread && matches!(t.at, At::In(_))).count() + 1;
        self.most = self.most.max(running);
        At::In(name)
    }

    /// Every thread goes on until none can.
    fn settle(&mut self) {
        for _ in 0..1000 {
            let submitted = |w: &Self| w.ctx.shared.borrow().timer_queues.pool.next_call;
            let before = submitted(self);
            crate::win32::ipc::poll(&self.ctx, &mut self.m);
            let mut moved = self.made() != 0;
            for index in 0..self.threads.len() {
                moved |= self.goes_on(index);
            }
            moved |= self.aside_goes_on();
            if !moved && submitted(self) == before {
                return;
            }
        }
        panic!("the pool's threads never settle: {:?}", self.log);
    }

    /// What ran since the last line, as Windows' line of `case`.
    fn say(&mut self, case: &str) {
        self.settle();
        let ran = format!("[{}]", self.log.join(" "));
        self.log.clear();
        assert_eq!(ran, windows(case), "{case}, 64-bit {}", self.wide);
    }

    fn check(&self, case: &str, said: String) {
        assert_eq!(said, windows(case), "{case}, 64-bit {}", self.wide);
    }

    fn open(&mut self) {
        self.gate = true;
        self.settle();
    }

    // ── The probe's own functions ──

    fn pool_of(&mut self, max: u32) -> u64 {
        let pool = self.call("CreateThreadpool", &[0]);
        assert_ne!(pool, 0);
        if max != 0 {
            self.call("SetThreadpoolThreadMaximum", &[pool, max.into()]);
        }
        pool
    }

    /// The environment, written where the program has it.
    fn env(&mut self, given: Given) -> u64 {
        let at = self.place(0x9000);
        let size = u64::from(self.m.ptr_size());
        self.m.write_bytes_at(at, &[0; 0x48]).unwrap();
        self.m.write_u32_at(at, given.version.unwrap_or(3)).unwrap();
        let cancel = if given.cancel { CANCEL } else { 0 };
        for (index, value) in [given.pool, given.group, cancel, given.library].into_iter().enumerate() {
            self.m.write_ptr_at(at + (index as u64 + 1) * size, value).unwrap();
        }
        self.m.write_u32_at(at + 7 * size + 4, given.priority.unwrap_or(1)).unwrap();
        self.m.write_u32_at(at + 7 * size + 8, if self.wide { 0x48 } else { 0x28 }).unwrap();
        at
    }

    fn make(&mut self, function: &str, callback: u64, name: &str, given: Given) -> u64 {
        let env = self.env(given);
        let args = [self.place(callback), self.context(name), env];
        let made = self.call(function, &args);
        assert_ne!(made, 0, "{function} {name}");
        made
    }

    fn work(&mut self, name: &str, given: Given) -> u64 {
        self.make("CreateThreadpoolWork", WORK, name, given)
    }

    fn timer(&mut self, name: &str, given: Given) -> u64 {
        self.make("CreateThreadpoolTimer", TIMER, name, given)
    }

    fn wait(&mut self, name: &str, given: Given) -> u64 {
        self.make("CreateThreadpoolWait", WAIT, name, given)
    }

    fn simple(&mut self, name: &str, given: Given) -> u64 {
        self.make("TrySubmitThreadpoolCallback", SIMPLE, name, given)
    }

    fn submit(&mut self, work: u64) {
        self.call("SubmitThreadpoolWork", &[work]);
    }

    /// `hold`'s callback is under way, waiting for the gate.
    fn start(&mut self, hold: u64) {
        self.gate = false;
        self.submit(hold);
        self.settle();
        assert!(self.threads.iter().any(|t| t.at == At::In("H".into())));
    }

    /// SetThreadpoolTimer(Ex) due at once, in a minute, or (None) never.
    fn set_timer(&mut self, function: &str, timer: u64, due: Option<i64>, period: u64) -> u64 {
        let at = self.place(0x9100);
        self.m.write_u64_at(at, (due.unwrap_or(0) * -10_000) as u64).unwrap();
        let ret = self.call(function, &[timer, if due.is_some() { at } else { 0 }, period, 0]);
        self.settle();
        ret
    }

    fn timer_line(&mut self, case: &str, timer: u64, due: Option<i64>) {
        let ret = self.set_timer("SetThreadpoolTimerEx", timer, due, 0);
        let set = self.call("IsThreadpoolTimerSet", &[timer]);
        self.check(case, format!("ret={ret} set={set}"));
    }

    fn event(&mut self) -> u64 {
        self.call("CreateEventW", &[0, 0, 0, 0])
    }

    fn at_once(&mut self, case: &str, pool: u64, n: usize) {
        self.gate = false;
        (self.most, self.calls) = (0, 0);
        let work = self.work("A", Given { pool, ..Given::default() });
        for _ in 0..n {
            self.submit(work);
        }
        self.settle();
        let most = self.most;
        self.gate = true;
        self.wait_for("WaitForThreadpoolWorkCallbacks", &[work, 0]);
        self.check(case, format!("submitted={n} at-once={most} in-all={} most={}", self.calls, self.most));
        self.log.clear();
    }

    fn workers(&self) -> usize {
        self.threads.iter().filter(|t| t.entry == POOL_WORKER && t.at != At::Ended).count()
    }
}

fn both(round: impl Fn(&mut World)) {
    for wide in [false, true] {
        round(&mut World::new(wide));
    }
}

#[test]
fn a_pool_and_a_group_are_made_with_the_last_error_left_alone() {
    both(|w| {
        w.call("SetLastError", &[DEAD.into()]);
        for (function, case) in [("CreateThreadpool", "make"), ("CreateThreadpoolCleanupGroup", "group")] {
            let made = w.call(function, &[0]);
            let error = w.call("GetLastError", &[]);
            w.check(case, format!("ret={} gle={error}", u32::from(made != 0)));
        }
    });
}

#[test]
fn a_pool_runs_no_more_callbacks_at_once_than_its_maximum() {
    both(|w| {
        let pool = w.pool_of(1);
        w.at_once("limit-1", pool, 5);
        let pool = w.pool_of(3);
        w.at_once("limit-3", pool, 10);
        // A minimum above the maximum raises it, a maximum below the
        // minimum lowers that.
        let pool = w.pool_of(2);
        let ret = w.call("SetThreadpoolThreadMinimum", &[pool, 4]);
        w.check("max2-min4", format!("ret={ret}"));
        let pool = w.pool_of(0);
        let ret = w.call("SetThreadpoolThreadMinimum", &[pool, 4]);
        w.call("SetThreadpoolThreadMaximum", &[pool, 2]);
        w.check("min4-max2", format!("ret={ret}"));
        let limits = |w: &World| {
            let shared = w.ctx.shared.borrow();
            let limits: Vec<(u32, u32)> = shared.timer_queues.pools.limits();
            limits
        };
        assert!(limits(w).contains(&(4, 4)) && limits(w).contains(&(2, 2)));
    });
}

#[test]
fn a_changed_limit_is_the_one_callbacks_run_by() {
    // (The second lines of `max2-min4` and `min4-max2`.)
    let second = |case: &str| WINDOWS.lines().filter_map(|line| line.strip_prefix(case)?.strip_prefix(' ')).nth(1).unwrap().to_string();
    both(|w| {
        for (case, calls) in [("max2-min4", [("Maximum", 2), ("Minimum", 4)]), ("min4-max2", [("Minimum", 4), ("Maximum", 2)])] {
            let pool = w.pool_of(0);
            for (which, count) in calls {
                w.call(&format!("SetThreadpoolThread{which}"), &[pool, count]);
            }
            w.gate = false;
            (w.most, w.calls) = (0, 0);
            let work = w.work("A", Given { pool, ..Given::default() });
            (0..8).for_each(|_| w.submit(work));
            w.settle();
            let most = w.most;
            w.gate = true;
            w.wait_for("WaitForThreadpoolWorkCallbacks", &[work, 0]);
            assert_eq!(format!("submitted=8 at-once={most} in-all={} most={}", w.calls, w.most), second(case));
        }
    });
}

#[test]
fn a_maximum_of_0_runs_nothing_until_it_is_raised() {
    both(|w| {
        let pool = w.pool_of(0);
        let given = Given { pool, ..Given::default() };
        w.call("SetThreadpoolThreadMaximum", &[pool, 0]);
        let ret = w.simple("a", given);
        w.check("zero-submit", format!("ret={ret}"));
        w.say("zero");
        w.call("SetThreadpoolThreadMaximum", &[pool, 2]);
        w.say("zero-then-2");
        w.simple("b", given);
        w.say("zero-then-2-submit");
    });
}

#[test]
fn the_minimums_threads_are_there_at_once_and_stay_when_it_is_lowered() {
    both(|w| {
        let pool = w.pool_of(0);
        w.call("SetLastError", &[DEAD.into()]);
        let ret = w.call("SetThreadpoolThreadMinimum", &[pool, 3]);
        let error = w.call("GetLastError", &[]);
        w.settle();
        let more = w.workers();
        let lowered = w.call("SetThreadpoolThreadMinimum", &[pool, 0]);
        w.settle();
        w.check("min3", format!("ret={ret} gle={error} more-threads={more} min0 ret={lowered} more-threads={}", w.workers()));
        // Closed, they end, and nothing is kept of the pool.
        w.call("CloseThreadpool", &[pool]);
        w.settle();
        assert_eq!(w.workers(), 0);
        assert!(w.ctx.shared.borrow().timer_queues.pools.limits().is_empty());
    });
}

#[test]
fn a_thread_with_nothing_to_do_ends_after_30_seconds_unless_it_is_the_minimums() {
    both(|w| {
        let pool = w.pool_of(1);
        w.simple("a", Given { pool, ..Given::default() });
        w.settle();
        let (id, thread) = w.threads.iter().find(|t| t.entry == POOL_WORKER).map(|t| (t.param, t.id)).unwrap();
        let waits = w.ctx.shared.borrow().sync.wait_timeout_of(thread).unwrap();
        w.check("idle-seconds", (waits / 1000).to_string());
        assert!(matches!(step(&w.ctx, id, false), Step::Wait(_)));
        assert_eq!(step(&w.ctx, id, true), Step::End);
        w.call("SetThreadpoolThreadMinimum", &[pool, 1]);
        assert!(matches!(step(&w.ctx, id, true), Step::Wait(_)));
    });
}

#[test]
fn a_pool_of_one_runs_its_callbacks_one_after_another_on_one_thread() {
    both(|w| {
        let pool = w.pool_of(1);
        let given = Given { pool, ..Given::default() };
        let (a, b, hold) = (w.work("a", given), w.work("b", given), w.work("H", given));
        w.submit(hold);
        w.submit(a);
        w.submit(b);
        w.simple("s", given);
        w.submit(a);
        w.say("serial-held");
        w.gate = true;
        w.say("serial");
        let first = w.last;
        w.submit(a);
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[a, 0]);
        w.check("serial-same-thread", u32::from(first == w.last).to_string());
        let ret = w.call("SetThreadpoolThreadMinimum", &[pool, 1]);
        w.submit(a);
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[a, 0]);
        w.check("serial-min1", format!("ret={ret} same-thread {}", u32::from(first == w.last)));
        assert_eq!(w.workers(), 1);
        w.settle();
        w.log.clear();
        // The higher priority first, then in the order they came.
        w.start(hold);
        for (name, priority) in [("l", 2), ("n", 1), ("h", 0), ("k", 2), ("m", 1), ("g", 0)] {
            assert_eq!(w.simple(name, Given { priority: Some(priority), ..given }), 1);
        }
        w.gate = true;
        w.say("priority");
    });
}

#[test]
fn an_environment_is_taken_whatever_its_version_but_not_its_priority() {
    both(|w| {
        let make = |w: &mut World, case: &str, env: u64| {
            w.call("SetLastError", &[DEAD.into()]);
            let args = [w.place(WORK), w.context("a"), env];
            let made = w.call("CreateThreadpoolWork", &args);
            let error = w.call("GetLastError", &[]);
            w.check(case, format!("ret={} gle={error}", u32::from(made != 0)));
        };
        for version in 0..=4 {
            let env = w.env(Given { version: Some(version), ..Given::default() });
            make(w, &format!("env-version-{version}"), env);
        }
        let env = w.env(Given { priority: Some(3), ..Given::default() });
        make(w, "env-priority-3", env);
        let env = w.env(Given::default());
        let size = env + 7 * u64::from(w.m.ptr_size()) + 8;
        w.m.write_u32_at(size, 4).unwrap();
        make(w, "env-size-4", env);
        let env = w.env(Given { version: Some(1), priority: Some(77), ..Given::default() });
        make(w, "env-1-rest-ignored", env);
        // The timers, waits and simple callbacks look at it too.
        let env = w.env(Given { priority: Some(3), ..Given::default() });
        for function in ["CreateThreadpoolTimer", "CreateThreadpoolWait", "TrySubmitThreadpoolCallback"] {
            let args = [w.place(TIMER), 0, env];
            assert_eq!(w.call(function, &args), 0, "{function}");
        }
    });
}

#[test]
fn a_set_timer_says_whether_a_callback_was_still_to_come() {
    both(|w| {
        let far = Some(60_000);
        let t = w.timer("t", Given::default());
        w.timer_line("timer-new-null", t, None);
        w.timer_line("timer-new-far", t, far);
        w.timer_line("timer-far-far", t, far);
        w.timer_line("timer-far-null", t, None);
        w.timer_line("timer-null-null", t, None);
        w.timer_line("timer-due", t, Some(0));
        w.timer_line("timer-fired-null", t, None);
        w.set_timer("SetThreadpoolTimer", t, Some(0), 60_000);
        let set = w.call("IsThreadpoolTimerSet", &[t]);
        w.check("timer-periodic", format!("set={set}"));
        w.timer_line("timer-periodic-null", t, None);
        w.say("timer-calls");
        // Its callback under way.
        let t = w.timer("T", Given::default());
        w.set_timer("SetThreadpoolTimer", t, Some(0), 0);
        w.timer_line("timer-running-null", t, None);
        w.gate = true;
        w.say("timer-running-calls");
    });
}

#[test]
fn a_timer_of_a_busy_pool_waits_for_its_turn_and_can_be_taken_back() {
    both(|w| {
        let given = Given { pool: w.pool_of(1), ..Given::default() };
        let hold = w.work("H", given);
        let t = w.timer("t", given);
        let due = |w: &mut World| {
            w.start(hold);
            w.set_timer("SetThreadpoolTimer", t, Some(0), 0);
        };
        due(w);
        let set = w.call("IsThreadpoolTimerSet", &[t]);
        w.check("timer-queued", format!("set={set}"));
        w.timer_line("timer-queued-null", t, None);
        w.gate = true;
        w.say("timer-queued-null-calls");
        due(w);
        w.set_timer("SetThreadpoolTimer", t, None, 0);
        w.gate = true;
        w.say("timer-queued-plain-null-calls");
        due(w);
        let ret = w.set_timer("SetThreadpoolTimerEx", t, Some(0), 0);
        w.check("timer-queued-again", format!("ret={ret}"));
        w.gate = true;
        w.say("timer-queued-again-calls");
        due(w);
        w.wait_for("WaitForThreadpoolTimerCallbacks", &[t, 1]);
        w.log.push("waited".into());
        w.gate = true;
        w.say("timer-queued-wait-cancel-calls");
        due(w);
        w.call("CloseThreadpoolTimer", &[t]);
        w.gate = true;
        w.say("timer-queued-close-calls");
    });
}

#[test]
fn a_timer_due_again_while_its_callback_is_queued_adds_none() {
    both(|w| {
        let given = Given { pool: w.pool_of(1), ..Given::default() };
        let hold = w.work("H", given);
        w.start(hold);
        let t = w.timer("t", given);
        w.set_timer("SetThreadpoolTimer", t, Some(0), 200_000);
        for _ in 0..3 {
            // Its next period, come.
            w.m.write_u64(t as u32 + DUE_AT, 0).unwrap();
            let change = handle(&mut w.m, t as u32, 1);
            w.call("SetEvent", &[change.into()]);
            w.settle();
        }
        w.calls = 0;
        w.open();
        w.check("period-held", format!("at-once={}", w.calls));
        let ret = w.set_timer("SetThreadpoolTimerEx", t, None, 0);
        w.check("period-ex", format!("ret={ret}"));
    });
}

#[test]
fn a_set_wait_says_whether_it_was_waiting() {
    both(|w| {
        let (e, e2) = (w.event(), w.event());
        let object = w.wait("w", Given::default());
        let set = |w: &mut World, case: &str, wait: u64, event: u64| {
            let ret = w.call("SetThreadpoolWaitEx", &[wait, event, 0, 0]);
            w.settle();
            w.check(case, format!("ret={ret}"));
        };
        set(w, "wait-new-null", object, 0);
        set(w, "wait-new-event", object, e);
        set(w, "wait-event-event", object, e2);
        set(w, "wait-event-null", object, 0);
        set(w, "wait-null-null", object, 0);
        w.call("SetEvent", &[e]);
        set(w, "wait-signalled", object, e);
        set(w, "wait-fired-null", object, 0);
        assert_eq!(std::mem::take(&mut w.log), ["w01", "w0."]);
        // Behind another callback of a pool of one: signalled, it is
        // queued, and setting it does not take that back.
        let given = Given { pool: w.pool_of(1), ..Given::default() };
        let hold = w.work("H", given);
        let object = w.wait("w", given);
        let signalled = |w: &mut World| {
            w.start(hold);
            w.call("SetThreadpoolWait", &[object, e, 0]);
            w.call("SetEvent", &[e]);
            w.settle();
        };
        signalled(w);
        let taken = w.call("WaitForSingleObject", &[e, 0]) == u64::from(WAIT_TIMEOUT);
        w.check("wait-queued", format!("event-taken={}", u32::from(taken)));
        set(w, "wait-queued-null", object, 0);
        w.gate = true;
        w.say("wait-queued-null-calls");
        signalled(w);
        w.wait_for("WaitForThreadpoolWaitCallbacks", &[object, 1]);
        w.gate = true;
        w.say("wait-queued-wait-cancel-calls");
        signalled(w);
        set(w, "wait-queued-event", object, e2);
        w.gate = true;
        w.say("wait-queued-event-calls");
        w.call("SetThreadpoolWait", &[object, 0, 0]);
        signalled(w);
        w.gate = true;
        w.say("wait-queued-calls");
        signalled(w);
        w.call("CloseThreadpoolWait", &[object]);
        w.gate = true;
        w.say("wait-queued-close-calls");
    });
}

#[test]
fn a_closed_pool_ends_what_is_under_way_and_runs_nothing_more() {
    both(|w| {
        let pool = w.pool_of(1);
        let given = Given { pool, ..Given::default() };
        let (hold, a) = (w.work("H", given), w.work("a", given));
        w.submit(hold);
        w.submit(a);
        w.simple("s", given);
        w.submit(a);
        w.settle();
        w.aside("CloseThreadpool", &[pool]);
        w.say("close-held");
        w.gate = true;
        w.say("close-after");
        w.submit(a);
        w.submit(a);
        w.say("close-submit-later");
        // The pool is there until the last of its objects is closed.
        assert_eq!(w.ctx.shared.borrow().timer_queues.pools.limits().len(), 1);
        w.call("CloseThreadpoolWork", &[a]);
        w.call("CloseThreadpoolWork", &[hold]);
        w.settle();
        w.check("close-all", format!("more-threads={}", w.workers()));
        assert!(w.ctx.shared.borrow().timer_queues.pools.limits().is_empty());
        // Callbacks of no object, closed before a thread took them.
        w.gate = false;
        let pool = w.pool_of(1);
        w.simple("S", Given { pool, ..Given::default() });
        w.simple("s", Given { pool, ..Given::default() });
        w.call("CloseThreadpool", &[pool]);
        w.log.push("closed".into());
        w.gate = true;
        w.say("close-simple");
        assert!(w.ctx.shared.borrow().timer_queues.pool.calls.is_empty());
    });
}

#[test]
fn what_a_closed_pool_drops_is_not_waited_for() {
    both(|w| {
        let pool = w.pool_of(1);
        let given = Given { pool, ..Given::default() };
        let (hold, a) = (w.work("H", given), w.work("a", given));
        w.submit(hold);
        w.submit(a);
        w.settle();
        w.call("CloseThreadpool", &[pool]);
        w.open();
        w.aside("WaitForThreadpoolWorkCallbacks", &[a, 0]);
        w.say("close-wait-queued");
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[a, 1]);
        w.log.push("cancelled".into());
        w.say("close-wait-queued-cancelled");
        // A timer set before, and what is submitted after.
        let pool = w.pool_of(0);
        let given = Given { pool, ..Given::default() };
        let (a, t) = (w.work("a", given), w.timer("t", given));
        w.set_timer("SetThreadpoolTimer", t, Some(60_000), 0);
        w.submit(a);
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[a, 0]);
        w.call("CloseThreadpool", &[pool]);
        w.set_timer("SetThreadpoolTimer", t, Some(0), 0);
        w.say("close-timer");
        w.submit(a);
        w.say("close-idle-submit");
        // (An environment of the closed pool, still there for its objects.)
        let ret = w.simple("s", given);
        w.check("close-simple-submit", format!("ret={ret}"));
        w.settle();
        assert!(w.log.is_empty());
    });
}

/// The members `group_round` makes behind a callback under way, closed with
/// or without cancelling.
fn group_round(w: &mut World, case: &str, cancel: u64) {
    let group = w.call("CreateThreadpoolCleanupGroup", &[]);
    let given = Given { pool: w.pool_of(1), group, cancel: true, ..Given::default() };
    let hold = w.work("H", given);
    w.start(hold);
    w.work("idle", given);
    let one = w.work("one", given);
    w.submit(one);
    let two = w.work("two", given);
    w.submit(two);
    w.submit(two);
    w.simple("simple", given);
    let closed = w.work("closed", given);
    w.submit(closed);
    w.call("CloseThreadpoolWork", &[closed]);
    let far = w.timer("far", given);
    w.set_timer("SetThreadpoolTimer", far, Some(60_000), 0);
    let due = w.timer("due", given);
    w.set_timer("SetThreadpoolTimer", due, Some(0), 0);
    let wait = w.wait("wait", given);
    let event = w.event();
    w.call("SetThreadpoolWait", &[wait, event, 0]);
    w.settle();
    let context = w.context("ctx");
    w.aside("CloseThreadpoolCleanupGroupMembers", &[group, cancel, context]);
    w.say(&format!("{case}-held"));
    w.gate = true;
    w.say(&format!("{case}-after"));
    w.call("SetEvent", &[event]);
    w.say(&format!("{case}-later"));
    assert!(w.ctx.shared.borrow().timer_queues.pool.objects.is_empty(), "the members are gone");
    // The group is as good as new.
    let again = w.work("again", given);
    w.submit(again);
    w.wait_for("WaitForThreadpoolWorkCallbacks", &[again, 0]);
    w.wait_for("CloseThreadpoolCleanupGroupMembers", &[group, 1, 0]);
    w.say(&format!("{case}-again"));
    let context = w.context("empty");
    w.wait_for("CloseThreadpoolCleanupGroupMembers", &[group, 1, context]);
    w.say(&format!("{case}-empty"));
    w.call("CloseThreadpoolCleanupGroup", &[group]);
    w.call("CloseThreadpool", &[given.pool]);
}

#[test]
fn closing_a_group_that_cancels_waits_for_the_callback_under_way_then_tells_of_each_member() {
    both(|w| group_round(w, "group-cancel", 1));
}

#[test]
fn closing_a_group_that_does_not_cancel_lets_its_queued_work_run_first() {
    both(|w| group_round(w, "group-finish", 0));
}

#[test]
fn a_group_without_a_cancel_callback_of_the_default_pool_or_closed_first() {
    both(|w| {
        let group = w.call("CreateThreadpoolCleanupGroup", &[]);
        let given = Given { pool: w.pool_of(1), group, ..Given::default() };
        let hold = w.work("H", given);
        w.start(hold);
        w.simple("simple", given);
        w.aside("CloseThreadpoolCleanupGroupMembers", &[group, 1, 0]);
        w.say("group-no-callback-held");
        w.gate = true;
        w.say("group-no-callback-after");
        // Work the program closed itself is waited for, and not told of.
        let given = Given { cancel: true, ..given };
        let hold = w.work("H", given);
        w.start(hold);
        w.call("CloseThreadpoolWork", &[hold]);
        w.aside("CloseThreadpoolCleanupGroupMembers", &[group, 1, 0]);
        w.say("group-closed-running-held");
        w.gate = true;
        w.say("group-closed-running-after");
        // On the default pool.
        let given = Given { pool: 0, ..given };
        let hold = w.work("H", given);
        w.start(hold);
        w.aside("CloseThreadpoolCleanupGroupMembers", &[group, 1, 0]);
        w.say("group-default-held");
        w.gate = true;
        w.say("group-default-after");
        // A group closed with a member in it: the member goes on.
        let a = w.work("a", given);
        w.call("CloseThreadpoolCleanupGroup", &[group]);
        w.submit(a);
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[a, 0]);
        w.say("group-closed-first");
    });
}

#[test]
fn a_callback_that_lets_go_of_its_thread_is_not_waited_for_by_its_group() {
    both(|w| {
        let group = w.call("CreateThreadpoolCleanupGroup", &[]);
        let pool = w.pool_of(1);
        w.simple("S", Given { pool, group, cancel: true, ..Given::default() });
        w.settle();
        w.aside("CloseThreadpoolCleanupGroupMembers", &[group, 0, 0]);
        assert_eq!(std::mem::take(&mut w.log), ["S1"]);
        let instance = w.ctx.shared.borrow().timer_queues.pool.instances.keys().next().copied().unwrap();
        w.call("DisassociateCurrentThreadFromCallback", &[instance.into()]);
        w.settle();
        assert_eq!(w.log, ["back"]);
    });
}

#[test]
fn an_io_object_of_a_group_is_waited_for_only_when_not_cancelling() {
    const NAME: u32 = 0x9300;
    const BUFFER: u64 = 0x9400;
    const OVERLAPPED: u64 = 0x9500;
    const N: u64 = 0x9600;
    both(|w| {
        // (A pipe name of each process's own: they are the machine's.)
        let name: &[u8] = if w.wide { b"\\\\.\\pipe\\pool2834w\0" } else { b"\\\\.\\pipe\\pool2834n\0" };
        for (cancel, held, read) in [(1, "group-io-cancel-pending", "group-io-cancel-read"), (0, "group-io-pending", "group-io-read")] {
            w.m.write_bytes(NAME, name).unwrap();
            w.m.write_bytes(OVERLAPPED as u32, &[0; 32]).unwrap();
            w.gate = true;
            let server = w.call("CreateNamedPipeA", &[NAME.into(), 0x4000_0003, 0, 4, 512, 512, 0, 0]);
            let client = w.call("CreateFileA", &[NAME.into(), 0xC000_0000, 0, 0, 3, 0, 0]);
            assert!(server as u32 != u32::MAX && client as u32 != u32::MAX);
            let group = w.call("CreateThreadpoolCleanupGroup", &[]);
            let env = Given { pool: w.pool_of(1), group, cancel: true, ..Given::default() };
            let env = w.env(env);
            let args = [server, w.place(IO), w.context("io"), env];
            let io = w.call("CreateThreadpoolIo", &args);
            assert_ne!(io, 0);
            w.call("StartThreadpoolIo", &[io]);
            assert_eq!(w.call("ReadFile", &[server, BUFFER, 4, 0, OVERLAPPED]), 0);
            w.aside("CloseThreadpoolCleanupGroupMembers", &[group, cancel, 0]);
            w.say(held);
            assert_eq!(w.call("WriteFile", &[client, BUFFER + 0x80, 4, N, 0]), 1);
            w.say(read);
            w.call("CloseHandle", &[client]);
            w.call("CloseHandle", &[server]);
        }
    });
}

#[test]
fn a_callback_library_is_loaded_once_more_while_a_callback_runs() {
    use crate::win32::{modrefs, LoadedModule};
    const BASE: u32 = 0x1000_0000;
    both(|w| {
        // (Its memory may stay a while after it is unloaded: `unload`.)
        let listed = |w: &World| crate::win32::unload::is_module(&w.ctx, BASE);
        let loaded = |w: &World, case: &str, _: u64| w.check(case, format!("loaded={}", u32::from(listed(w))));
        // LoadLibrary, as far as what holds the DLL goes.
        let load = |w: &World| {
            if !listed(w) {
                let module = LoadedModule { name: "race.dll".into(), image_base: BASE, size: 0x1000, ..Default::default() };
                w.ctx.modules.borrow_mut().push(module);
                modrefs::mapped(&w.ctx, BASE, None);
                modrefs::ready(&w.ctx, BASE);
            }
            modrefs::add(&w.ctx, BASE);
        };
        let library = u64::from(BASE);
        load(w);
        let pool = w.pool_of(1);
        let hold = w.work("H", Given { pool, ..Given::default() });
        let given = Given { pool, library, ..Given::default() };
        let work = w.work("A", given);
        loaded(w, "race-start", library);
        w.call("FreeLibrary", &[library]);
        loaded(w, "race-idle", library);
        load(w);
        w.start(hold);
        w.submit(work);
        w.call("FreeLibrary", &[library]);
        loaded(w, "race-queued", library);
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[work, 1]);
        loaded(w, "race-queue-cancelled", library);
        w.open();
        w.gate = false;
        load(w);
        w.submit(work);
        w.settle();
        w.call("FreeLibrary", &[library]);
        loaded(w, "race-running", library);
        w.gate = true;
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[work, 0]);
        loaded(w, "race-done", library);
        w.call("CloseThreadpoolWork", &[work]);
        loaded(w, "race-closed", library);
        w.settle();
        w.log.clear();
        // Gone when the callback's turn comes: none is made, and none is
        // waited for.
        let work = w.work("a", given);
        w.submit(work);
        w.say("race-gone-before");
        w.wait_for("WaitForThreadpoolWorkCallbacks", &[work, 0]);
        assert!(w.ctx.shared.borrow().timer_queues.pool.calls.is_empty());
    });
}

#[test]
fn a_pools_threads_have_the_stack_it_was_given() {
    both(|w| {
        let at = w.place(0x9700);
        let size = u64::from(w.m.ptr_size());
        let sizes = [None, Some((0x20_0000, 0x2000)), Some((0x1_2345, 0x123)), Some((0x2_0000, 0x4_0000)), Some((0, 0)), Some((0x30_0000, 0)), Some((0, 0x3000))];
        for (index, given) in sizes.into_iter().enumerate() {
            let case = format!("stack-{}", index as i32 - 1);
            let pool = w.pool_of(1);
            if let Some((reserve, commit)) = given {
                w.m.write_ptr_at(at, reserve).unwrap();
                w.m.write_ptr_at(at + size, commit).unwrap();
                let ret = w.call("SetThreadpoolStackInformation", &[pool, at]);
                w.check(&format!("{case}-set"), format!("{reserve:#x} {commit:#x} ret={ret} gle=0"));
            }
            let ret = w.call("QueryThreadpoolStackInformation", &[pool, at]);
            let (reserve, commit) = (w.m.read_ptr_at(at).unwrap(), w.m.read_ptr_at(at + size).unwrap());
            w.check(&format!("{case}-query"), format!("ret={ret} gle=0 reserve={reserve:#x} commit={commit:#x}"));
            w.simple("a", Given { pool, ..Given::default() });
            w.check(&case, format!("stack={:#x}", w.m.stacks.last().unwrap()));
            w.settle();
        }
        for (function, case) in [("QueryThreadpoolStackInformation", "stack-query-null"), ("SetThreadpoolStackInformation", "stack-set-null")] {
            let pool = w.pool_of(1);
            let ret = w.call(function, &[pool, 0]);
            let error = w.call("GetLastError", &[]);
            w.check(case, format!("ret={ret} gle={error}"));
        }
    });
}

/// A pool's least number of threads wait again each time their wait is
/// over, and in a process that ends every wait is over at once (#2860).
#[test]
fn a_pools_waiting_thread_leaves_as_its_process_ends() {
    both(|w| {
        let pool = w.pool_of(1);
        assert_eq!(w.call("SetThreadpoolThreadMinimum", &[pool, 1]), 1);
        w.settle();
        let index = w.threads.iter().position(|thread| thread.entry == POOL_WORKER).expect("the pool's one thread");
        assert_eq!(w.threads[index].at, At::Waits);
        // As on a CPU of its own, where a wait does not come off it.
        w.m.suspends = false;
        w.m.ends = Some(std::cell::Cell::new(100));
        w.m.thread = w.threads[index].id;
        let param = u64::from(w.threads[index].param);
        crate::win32::nt::call(&w.ctx, &mut w.m, POOL_WORKER, &[param]).expect("back to its runner, which ends it");
    });
}

#[test]
fn a_callback_no_thread_can_be_made_for_is_refused() {
    let mut w = World::new(true);
    let entries = [(POOL_CALL.to_string(), CALL_ENTRY)];
    w.ctx = ApiContext { builtin: std::rc::Rc::new(entries.into_iter().collect()), ..w.ctx };
    let pool = w.pool_of(1);
    let env = w.env(Given { pool, ..Given::default() });
    let args = [w.place(SIMPLE), 0, env];
    assert_eq!(w.call("TrySubmitThreadpoolCallback", &args), 0);
    assert!(w.ctx.shared.borrow().timer_queues.pool.calls.is_empty());
    assert_eq!(w.call("SetThreadpoolThreadMinimum", &[pool, 1]), 0);
}

/// The functions reach both kinds of program with their stack slots.
#[test]
fn the_functions_are_there_for_both_kinds_of_program() {
    for (name, count) in [
        ("CreateThreadpool", 1), ("CloseThreadpool", 1), ("SetThreadpoolThreadMaximum", 2), ("SetThreadpoolThreadMinimum", 2),
        ("SetThreadpoolStackInformation", 2), ("QueryThreadpoolStackInformation", 2), ("CreateThreadpoolCleanupGroup", 0),
        ("CloseThreadpoolCleanupGroup", 1), ("CloseThreadpoolCleanupGroupMembers", 3), ("SetThreadpoolTimerEx", 4), ("SetThreadpoolWaitEx", 4),
    ] {
        let import = ImportName::ByName(name.into());
        both(|w| {
            for dll in ["KERNEL32.dll", "api-ms-win-core-threadpool-l1-2-0.dll"] {
                let has = if w.wide { w.ctx.arg_count64(dll, &import) } else { SystemCalls::arg_count(&w.ctx, dll, &import) };
                assert_eq!(has, Some(count), "{dll} {name}, 64-bit {}", w.wide);
            }
        });
    }
}
