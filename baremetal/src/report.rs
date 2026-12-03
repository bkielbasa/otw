//! The status and profile reports (OTW_TRACE_STATUS, OTW_PROFILE), every
//! ten seconds (OTW_PROFILE_SECONDS), on a task of their own.
//!
//! They used to be made in the desktop's own loop: summing 65,536 samples
//! and writing a few kilobytes to the serial port took the desktop's step
//! up to 330 ms every ten seconds, while keys waited and then arrived in a
//! burst (#105) — the profiler disturbing what it measured. Kernel tasks
//! are not preempted, so the task also steps aside (`sched::yield_now`)
//! between pieces of its work, for the desktop when it shares a CPU.

use core::sync::atomic::{AtomicU64, Ordering};

/// Seconds between reports.
pub fn interval_s() -> u64 {
    static INTERVAL: AtomicU64 = AtomicU64::new(0);
    if INTERVAL.load(Ordering::Relaxed) == 0 {
        let seconds = otw_vm::platform::env::var("OTW_PROFILE_SECONDS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|&s| s > 0);
        INTERVAL.store(seconds.unwrap_or(10), Ordering::Relaxed);
    }
    INTERVAL.load(Ordering::Relaxed)
}

/// Start the reports' task (when there is something to report).
pub fn start() {
    let status = otw_vm::platform::env::var("OTW_TRACE_STATUS").is_ok_and(|v| v != "0");
    if !status && !crate::profile::on() {
        return;
    }
    crate::sched::spawn(|| {
        let _tag = crate::profile::on().then(|| crate::sched::tagged(crate::profile::tag("[report]")));
        loop {
            // At the next multiple of the interval, as before.
            let every = interval_s() * 1_000_000;
            let now = crate::apic::now_us();
            crate::sched::sleep_us(every - now % every);
            crate::process::report();
            crate::sched::yield_now();
            crate::process::profile_report();
            crate::sched::yield_now();
            crate::latency::report();
        }
    });
}

/// The reports' work, in spells of at most 2 ms between steps aside (the
/// desktop's step should take well under 20 ms).
pub struct Steps(crate::pace::Pace);

impl Steps {
    pub fn new() -> Self {
        Self(crate::pace::Pace::new(2_000, crate::apic::now_us()))
    }

    /// A piece of the work done: step aside if its spell is over.
    pub fn step(&mut self) {
        if self.0.due(crate::apic::now_us()) {
            crate::sched::yield_now();
            self.0.restart(crate::apic::now_us());
        }
    }
}
