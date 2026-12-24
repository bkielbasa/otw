//! Task Manager's CPU figures (#2005): each process's, System Idle
//! Process's and the machine's, all the share of every logical
//! processor's time over the same interval, as Windows' Task Manager
//! shows them: the rows add up to about 100 and no process is above the
//! total.
//!
//! The kernel counts the time in timer ticks (each CPU's idle, kernel and
//! user time; each process's, with the kernel's own work charged to
//! System). The denominator is the ticks all the CPUs counted in the
//! interval, not the clock's microseconds times the CPUs: the two differ
//! when a CPU's tick does not match the clock (a timer that missed or
//! doubled ticks, the clock read on a CPU whose time-stamp counter is
//! off), and a process measured against one and the total against the
//! other disagree (a process at 64% with the total under 10%).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

/// The machine's processor time since start, all CPUs together
/// (microseconds): busy (kernel and user) and all (with idle).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MachineTimes {
    pub busy: u64,
    pub total: u64,
}

/// What a reading gives: each process's share and the machine's busy
/// share (percent of all the processors), System Idle Process being
/// `100 - busy`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shares {
    pub processes: BTreeMap<u32, f32>,
    pub busy: f32,
}

impl Shares {
    pub fn idle(&self) -> f32 {
        (100.0 - self.busy).max(0.0)
    }
}

/// Two readings of the processors' time make a percentage: what each
/// process (and the machine) used since the last one.
#[derive(Debug, Default)]
pub struct Sampler {
    last: Option<Reading>,
    shares: Shares,
}

#[derive(Clone, Debug, Default)]
struct Reading {
    /// Microseconds of the clock, and of the processors (None: not
    /// counted, the Linux runner).
    at: u64,
    machine: Option<MachineTimes>,
    processes: BTreeMap<u32, u64>,
}

impl Sampler {
    /// Take a reading: the shares since the last reading (none the first
    /// time). `at` is the clock (microseconds), used only when the
    /// processors' time is not counted (`machine` None): then the
    /// interval is the clock's times `cpus`. A reading in which no
    /// processor time passed (two in the same tick) keeps the last
    /// figures rather than divide by nothing.
    pub fn sample(&mut self, at: u64, cpus: usize, machine: Option<MachineTimes>, processes: BTreeMap<u32, u64>) -> Shares {
        let now = Reading { at, machine, processes };
        let Some(last) = &self.last else {
            self.last = Some(now);
            return self.shares.clone();
        };
        let counted = match (now.machine, last.machine) {
            (Some(now), Some(before)) => Some((now.busy.saturating_sub(before.busy), now.total.saturating_sub(before.total))),
            _ => None,
        };
        let all = match counted {
            Some((_, all)) => all,
            None => now.at.saturating_sub(last.at) * cpus.max(1) as u64,
        };
        if all == 0 {
            return self.shares.clone();
        }
        let share = |time: u64| (time as f32 * 100.0 / all as f32).min(100.0);
        let mut processes = BTreeMap::new();
        for (pid, &time) in &now.processes {
            let before = last.processes.get(pid).copied().unwrap_or(time);
            processes.insert(*pid, share(time.saturating_sub(before)));
        }
        let busy = match counted {
            Some((busy, _)) => share(busy),
            None => processes.values().sum::<f32>().min(100.0),
        };
        self.shares = Shares { processes, busy };
        self.last = Some(now);
        self.shares.clone()
    }
}

#[cfg(test)]
#[path = "cpu_share_tests.rs"]
mod tests;
