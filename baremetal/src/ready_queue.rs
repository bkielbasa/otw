//! The tasks ready to run, and which a CPU takes next (#3008).
//!
//! One queue in the order of arrival made a task that had just woken (its
//! event was set, its time was up) wait behind every thread that was only
//! turned out at a timer tick: with `n` busy threads queued and `c` CPUs,
//! about `n / c` milliseconds, each time. A program whose thread answers
//! input, and the desktop's own task, wake many times a second and do
//! little each time; the busy threads lose nothing by letting them go
//! first.
//!
//! So a ready task has a [`Rank`]:
//!
//! - [`Rank::First`]: the desktop's task, woken. Taken before any other.
//!   (One task, which sleeps at the end of each step: it cannot keep the
//!   others out.)
//! - [`Rank::Woken`]: a task whose wait or sleep ended, or a new one.
//!   Taken before the turned-out ones, in the order they woke.
//! - [`Rank::Turn`]: a task that gave way or was turned out at a tick,
//!   with its work unfinished. In the order they left their CPUs.
//!
//! Threads that wake each other without end must not keep a busy thread
//! out for good: after [`PASSES`] woken tasks taken past a waiting
//! turned-out one, the next taken is the turned-out one. A busy thread
//! gets one turn in five at the least; a woken one waits for one busy
//! thread's turn at the most for each four of its kind ahead.
//!
//! A CPU takes only what it may run (a thread kept to some CPUs, #2588);
//! the others keep their places.
//!
//! Pure logic. tests/baremetal_sched_queue.rs runs its tests on the host.

use alloc::collections::VecDeque;

/// Why a task is ready.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rank {
    /// The desktop's task, woken.
    First,
    /// Its wait or sleep ended, or it is new.
    Woken,
    /// It gave way or was turned out with work left.
    Turn,
}

/// How many woken tasks in a row go ahead of a turned-out one that waits.
pub const PASSES: u32 = 4;

pub struct ReadyQueue<T> {
    first: VecDeque<T>,
    woken: VecDeque<T>,
    turn: VecDeque<T>,
    /// Woken tasks taken since a turned-out one was, while one waited.
    passed: u32,
}

impl<T> ReadyQueue<T> {
    pub const fn new() -> Self {
        ReadyQueue { first: VecDeque::new(), woken: VecDeque::new(), turn: VecDeque::new(), passed: 0 }
    }

    pub fn push(&mut self, task: T, rank: Rank) {
        match rank {
            Rank::First => self.first.push_back(task),
            Rank::Woken => self.woken.push_back(task),
            Rank::Turn => self.turn.push_back(task),
        }
    }

    /// The task a CPU runs next, of those it `may_run`.
    pub fn take(&mut self, may_run: impl Fn(&T) -> bool) -> Option<T> {
        if let Some(at) = self.first.iter().position(&may_run) {
            return self.first.remove(at);
        }
        let woken = self.woken.iter().position(&may_run);
        let turn = self.turn.iter().position(&may_run);
        match (woken, turn) {
            (Some(at), Some(_)) if self.passed < PASSES => {
                self.passed += 1;
                self.woken.remove(at)
            }
            (Some(at), None) => self.woken.remove(at),
            (_, Some(at)) => {
                self.passed = 0;
                self.turn.remove(at)
            }
            (None, None) => None,
        }
    }

    /// Every task, in no order that matters.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.first.iter().chain(self.woken.iter()).chain(self.turn.iter())
    }

    pub fn len(&self) -> usize {
        self.first.len() + self.woken.len() + self.turn.len()
    }
}

#[cfg(test)]
#[path = "ready_queue_tests.rs"]
mod tests;
