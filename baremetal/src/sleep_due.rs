//! When the next sleeping task is due, kept where a timer tick can read
//! it without the scheduler's locks (#3008).
//!
//! A sleeper whose time is up (a sleep, or a wait's time limit) becomes
//! ready only when some CPU looks at the sleepers: an idle one at its
//! tick, or a task that gives way, sleeps or ends. A CPU in a program's
//! code left it at its tick only when the ready queue held something. So
//! with every CPU in program code and the queue empty nobody looked: the
//! sleeper stayed asleep past its time for as long as the busy threads
//! made no call that looks, and the queue stayed empty because of it. The
//! desktop's own task sleeps a millisecond at a time and was held up so.
//!
//! Now the earliest due time is kept in one word ([`Earliest`]), and the
//! tick reads it ([`tick_gives_way`]): one load, no lock. The first CPU
//! whose tick finds it passed takes the word (so the others' ticks, which
//! may come at the same instant, go on with their programs), leaves the
//! program and looks at the sleepers; what it finds due it makes ready,
//! and the rest of the CPUs see the queue at their ticks.
//!
//! The word is written with the sleepers' list locked (a task added, a
//! look done) and taken without: a tick that takes it is followed by a
//! look, which writes it again. It may name a time earlier than any
//! sleeper's (one woken since by an event): a look that finds nothing is
//! all that costs.
//!
//! Pure logic over an atomic. tests/baremetal_sched_queue.rs runs its
//! tests on the host.

use core::sync::atomic::{AtomicU64, Ordering};

/// No sleeper has a time.
const NONE: u64 = u64::MAX;

/// The earliest time (microseconds) a sleeping task is due.
pub struct Earliest(AtomicU64);

impl Earliest {
    pub const fn new() -> Self {
        Earliest(AtomicU64::new(NONE))
    }

    /// A task due at `due` joined the sleepers (their list is locked).
    pub fn add(&self, due: u64) {
        self.0.fetch_min(due, Ordering::SeqCst);
    }

    /// A look at the sleepers ended (their list still locked): the
    /// earliest time among those left, None with none left.
    pub fn set(&self, due: Option<u64>) {
        self.0.store(due.unwrap_or(NONE), Ordering::SeqCst);
    }

    /// From a timer tick at `now`: whether a sleeper is due and this CPU
    /// is the one to look. One CPU alone is told so for one time; the
    /// caller looks at the sleepers next (and so sets the word again).
    pub fn claim(&self, now: u64) -> bool {
        let seen = self.0.load(Ordering::Relaxed);
        seen <= now && self.0.compare_exchange(seen, NONE, Ordering::SeqCst, Ordering::Relaxed).is_ok()
    }

    /// The time kept (None: no sleeper has one), for the tests.
    #[cfg(test)]
    pub fn get(&self) -> Option<u64> {
        let due = self.0.load(Ordering::SeqCst);
        (due != NONE).then_some(due)
    }
}

/// Whether a CPU whose timer tick came in a program's code at `now`
/// leaves it for the scheduler: a task is `queued` for it, a sleeper was
/// `made_due` by an interrupt handler and this CPU is the one to look, or
/// a sleeper's time is up and this CPU is the one to look. (`made_due`
/// and the claim are asked only when nothing is queued: a CPU that leaves
/// anyway looks at the sleepers too.) Not for a sleeper while a CPU is
/// `idle`: that one looks at its own tick, as soon, and runs the sleeper
/// without a busy thread losing its CPU for it.
pub fn tick_gives_way(queued: bool, idle: bool, made_due: impl FnOnce() -> bool, earliest: &Earliest, now: u64) -> bool {
    queued || (!idle && (made_due() || earliest.claim(now)))
}

#[cfg(test)]
#[path = "sleep_due_tests.rs"]
mod tests;
