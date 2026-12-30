//! Which processes are too long about ending, and are given up by the
//! kernel's watch over them.
//!
//! A process that ends goes once each of its threads has come back out of
//! the call it is in. Two kinds of thread never do:
//!
//! - one looping in OTW's code with the process's lock in hand (#572):
//!   the lock stays busy, [`Late::Busy`];
//! - one looping there that waits in its loop (#2860). As the process
//!   ends each wait returns at once, giving the lock up for a moment, so
//!   the lock is there for whoever asks, and the process looked as if it
//!   ended the usual way, for as long as one cared to look: Shotcut's
//!   window stayed for minutes, and ending the process by force changed
//!   nothing, as it was ending already. [`Late::Lingers`].
//!
//! So a process whose end is settled, with none of its code to run any
//! more, has [`LINGERING_GRACE_US`] for its threads to go, whatever they
//! do with its lock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Ending, ENDING_GRACE_US, EXITING_GRACE_US};

/// How long the threads of a process whose end is settled may take to
/// stop. Each has only the call it is in to come back from, but that may
/// be a long one (a large file being written): as long as an exiting
/// process may keep its lock.
pub const LINGERING_GRACE_US: u64 = EXITING_GRACE_US;

/// What a look finds of a process that is still there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub pid: u32,
    /// It was ended from outside (TerminateProcess, End task, log off).
    pub terminated: bool,
    /// It has ended, and only waits for its threads to stop.
    pub ended: bool,
    /// A thread of it asked for its end (ExitProcess) and may still be
    /// telling its DLLs (#583): the program's code, which may take its time.
    pub exit_asked: bool,
    /// TerminateThread ended the thread that holds its lock (#582).
    pub stuck: bool,
}

/// Why a process is overdue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Late {
    /// To be given up if its lock is busy.
    Busy,
    /// To be given up whether its lock is busy or not.
    Lingers,
}

/// The processes seen ending, look after look.
#[derive(Debug)]
pub struct Watch {
    /// Ended from outside, exiting of themselves, and those whose lock an
    /// ended thread keeps: a call may hold it a while as it ends, so for
    /// the last only far longer counts.
    ended: Ending,
    exiting: Ending,
    stuck: Ending,
    lingering: Ending,
}

impl Default for Watch {
    fn default() -> Self {
        Self::new()
    }
}

impl Watch {
    pub fn new() -> Self {
        Self {
            ended: Ending::new(ENDING_GRACE_US),
            exiting: Ending::new(EXITING_GRACE_US),
            stuck: Ending::new(EXITING_GRACE_US),
            lingering: Ending::new(LINGERING_GRACE_US),
        }
    }

    /// The processes overdue at `now_us`, each once, of those `seen` there.
    pub fn overdue(&mut self, now_us: u64, seen: &[Seen]) -> Vec<(u32, Late)> {
        let those = |which: fn(&Seen) -> bool| -> Vec<u32> { seen.iter().filter(|s| which(s)).map(|s| s.pid).collect() };
        let exits = |s: &Seen| !s.terminated && (s.ended || s.exit_asked);
        let lingering = self.lingering.overdue(now_us, &those(|s| s.terminated || s.ended));
        let mut busy = self.ended.overdue(now_us, &those(|s| s.terminated));
        busy.extend(self.exiting.overdue(now_us, &those(exits)));
        busy.extend(self.stuck.overdue(now_us, &those(|s| s.stuck && !s.terminated && !s.ended && !s.exit_asked)));
        busy.retain(|pid| !lingering.contains(pid));
        lingering.into_iter().map(|pid| (pid, Late::Lingers)).chain(busy.into_iter().map(|pid| (pid, Late::Busy))).collect()
    }

    /// Process `pid`'s lock was there for the asking: it is looked at anew
    /// for that. (Its threads' time to stop goes on.)
    pub fn answered(&mut self, pid: u32) {
        self.ended.forget(pid);
        self.exiting.forget(pid);
        self.stuck.forget(pid);
    }

    /// Process `pid` was given up.
    pub fn forget(&mut self, pid: u32) {
        self.answered(pid);
        self.lingering.forget(pid);
    }

    /// Since when process `pid` has been seen ending.
    pub fn since(&self, pid: u32) -> Option<u64> {
        [&self.lingering, &self.ended, &self.exiting].into_iter().filter_map(|list| list.since(pid)).min()
    }
}

#[cfg(test)]
#[path = "late_tests.rs"]
mod tests;
