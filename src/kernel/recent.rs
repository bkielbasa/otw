//! The last API calls of each thread of a process, for the log when the
//! process ends in a fault (`OTW_LAST_CALLS=N`: the last N per thread).
//!
//! An intermittent crash (#124: an `int3` in Firefox's allocator, a double
//! free) shows only where it ended; what led to it is in what the threads
//! called just before, in which order, and which calls came off the CPU
//! to be made again. Each call gets a number in the process's order of
//! calls, so the threads' lists can be read side by side.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, VecDeque};

/// How a recorded call ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Still under way (the crash came in it, or in a callback it made).
    Running,
    Returned(u64),
    /// The thread came off the CPU: the call is made again later.
    OffCpu,
}

#[derive(Clone, Debug)]
struct Call {
    number: u64,
    what: String,
    ended: Ended,
}

/// The calls, by thread.
#[derive(Debug)]
pub struct Recent {
    per_thread: usize,
    next: u64,
    threads: BTreeMap<u32, VecDeque<Call>>,
}

impl Recent {
    pub fn new(per_thread: usize) -> Self {
        Self { per_thread: per_thread.max(1), next: 0, threads: BTreeMap::new() }
    }

    /// From `OTW_LAST_CALLS` (a number of calls per thread), if set.
    pub fn from_env() -> Option<Self> {
        let value = std::env::var("OTW_LAST_CALLS").ok()?;
        let per_thread = value.trim().parse().ok().filter(|&n: &usize| n > 0)?;
        Some(Self::new(per_thread))
    }

    /// A call `thread` makes (`what`: its name and arguments); its number.
    pub fn begin(&mut self, thread: u32, what: String) -> u64 {
        let number = self.next;
        self.next += 1;
        let calls = self.threads.entry(thread).or_default();
        if calls.len() >= self.per_thread {
            calls.pop_front();
        }
        calls.push_back(Call { number, what, ended: Ended::Running });
        number
    }

    /// How call `number` of `thread` ended.
    pub fn end(&mut self, thread: u32, number: u64, ended: Ended) {
        if let Some(call) = self.threads.get_mut(&thread).and_then(|calls| calls.iter_mut().rev().find(|c| c.number == number)) {
            call.ended = ended;
        }
    }

    /// A thread ended: its calls are no longer of interest.
    pub fn forget(&mut self, thread: u32) {
        self.threads.remove(&thread);
    }

    /// Every thread's calls, `faulting` (the thread that crashed) first,
    /// then the others by their last call, latest first.
    pub fn report(&self, faulting: u32) -> String {
        let mut order: Vec<(&u32, &VecDeque<Call>)> = self.threads.iter().collect();
        order.sort_by_key(|(thread, calls)| (**thread != faulting, std::cmp::Reverse(calls.back().map_or(0, |c| c.number))));
        let mut out = String::new();
        for (thread, calls) in order {
            out.push_str(&format!("[calls] thread {thread}{}:\n", if *thread == faulting { " (faulted)" } else { "" }));
            for call in calls {
                let ended = match call.ended {
                    Ended::Running => "under way".to_string(),
                    Ended::Returned(value) => format!("= {value:#x}"),
                    Ended::OffCpu => "off the CPU (made again)".to_string(),
                };
                out.push_str(&format!("[calls]   #{} {} {ended}\n", call.number, call.what));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_calls_of_each_thread_in_order() {
        let mut recent = Recent::new(2);
        let a = recent.begin(1, "A".into());
        recent.end(1, a, Ended::Returned(1));
        let b = recent.begin(2, "B".into());
        recent.end(2, b, Ended::OffCpu);
        let c = recent.begin(1, "C".into());
        let d = recent.begin(1, "D".into());
        recent.end(1, c, Ended::Returned(0));
        let _ = d;
        let report = recent.report(2);
        // Thread 2 (faulted) first; thread 1 keeps its last two calls.
        assert_eq!(
            report,
            "[calls] thread 2 (faulted):\n[calls]   #1 B off the CPU (made again)\n\
             [calls] thread 1:\n[calls]   #2 C = 0x0\n[calls]   #3 D under way\n"
        );
        recent.forget(1);
        assert!(!recent.report(2).contains("thread 1"));
    }

    #[test]
    fn needs_a_count() {
        assert_eq!(Recent::new(0).per_thread, 1);
    }
}
