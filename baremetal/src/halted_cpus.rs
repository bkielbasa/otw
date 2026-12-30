//! The CPUs halted for want of work, and how one is woken without a wake
//! ever being lost (#2293): a bit for each CPU the kernel can run (the set
//! had 64, and CPU 64 took CPU 0's).
//!
//! A CPU with nothing to do marks itself, looks for work once more, and
//! only then halts ([`HaltedCpus::halt`]). Whoever makes work ready does
//! so first and looks at the marks after ([`HaltedCpus::wake`]). One of
//! the two therefore sees the other:
//!
//! - Work under a lock (the scheduler's queue): the CPU's last look and
//!   the queueing each hold the lock, so one comes first. The queueing
//!   first: the look finds the work. The look first: its mark, made
//!   before it, is seen by whoever took the lock after it.
//! - Work told of without a lock ([`Due`], an interrupt handler's): a mark
//!   and a look on each side, all `SeqCst`. Those have one order, in which
//!   the later of the two marks comes before the look on its side.
//!   (Release and acquire would not do: each side could keep its mark in
//!   its store buffer and see nothing of the other's.)
//!
//! The mark is taken off by the one who wakes, not by the CPU as it comes
//! round: two wakes at once go to two CPUs. A CPU whose mark is off always
//! looks again before it halts, or has an interrupt on its way that makes
//! it look.
//!
//! Pure logic over atomics: the interrupts and the queue are `sched`'s.
//! tests/baremetal_halted_cpus.rs runs its tests on the host.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The most CPUs marked (as many as the kernel runs).
pub const MAX: usize = 256;

/// A mark for each CPU, on one cache line: a machine of up to 64 CPUs
/// writes the first word only, and reading the rest costs no miss.
#[repr(align(64))]
pub struct HaltedCpus([AtomicU64; MAX / 64]);

impl HaltedCpus {
    pub const fn new() -> Self {
        HaltedCpus([const { AtomicU64::new(0) }; MAX / 64])
    }

    /// Whether CPU `cpu` is marked. (Below [`MAX`], as each `cpu` here.)
    pub fn contains(&self, cpu: usize) -> bool {
        self.0[cpu / 64].load(Ordering::SeqCst) & bit(cpu) != 0
    }

    /// Whether some CPU is marked: it looks at the sleepers at its next
    /// timer tick, so a busy one need not (#3008).
    pub fn any(&self) -> bool {
        self.0.iter().any(|word| word.load(Ordering::Relaxed) != 0)
    }

    /// CPU `cpu`, the caller, has nothing to do: marked from before its
    /// last look for `work` until `wait` (told whether there was some)
    /// returns. Interrupts are off when it is called, and `wait` turns them
    /// on only as it halts: an interrupt sent meanwhile ends the halt.
    pub fn halt(&self, cpu: usize, work: impl FnOnce() -> bool, wait: impl FnOnce(bool)) {
        self.mark(cpu);
        wait(work());
        self.0[cpu / 64].fetch_and(!bit(cpu), Ordering::SeqCst);
    }

    fn mark(&self, cpu: usize) {
        self.0[cpu / 64].fetch_or(bit(cpu), Ordering::SeqCst);
    }

    /// Work became ready on CPU `me` (before this call): `send` an
    /// interrupt to each of up to `most` other halted CPUs, the lowest
    /// first. How many. Takes no lock.
    ///
    /// Once over the set is enough: a CPU marked after its word was read
    /// looks for work after that, and finds this.
    pub fn wake(&self, me: usize, most: usize, mut send: impl FnMut(usize)) -> usize {
        let mut woken = 0;
        for (index, word) in self.0.iter().enumerate() {
            let mut halted = word.load(Ordering::SeqCst);
            if index == me / 64 {
                halted &= !bit(me);
            }
            while halted != 0 {
                if woken == most {
                    return woken;
                }
                let lowest = halted.trailing_zeros() as usize;
                halted &= !bit(lowest);
                // Another waker may have taken this mark meanwhile: its
                // interrupt is for its own work, this wake goes to the next.
                if word.fetch_and(!bit(lowest), Ordering::SeqCst) & bit(lowest) != 0 {
                    send(index * 64 + lowest);
                    woken += 1;
                }
            }
        }
        woken
    }
}

/// CPU `cpu`'s bit in its word.
const fn bit(cpu: usize) -> u64 {
    1 << (cpu % 64)
}

/// Some sleeping task was made due without the scheduler's locks: it is in
/// no queue yet, and a CPU about to halt must look at the sleepers first.
pub struct Due(AtomicBool);

impl Due {
    pub const fn new() -> Self {
        Due(AtomicBool::new(false))
    }

    /// After the task was made due, before the halted CPUs are looked at.
    pub fn mark(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether a CPU must not halt: its last look, after its own mark.
    pub fn pending(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// From a timer tick in a program's code (#3008): whether a task was
    /// made due and this CPU is the one to look at the sleepers, which it
    /// does next. One CPU alone is told so for one mark: the ticks of the
    /// others go on with their programs. (No CPU is idle then, or the
    /// wake would have gone to it; one that halts meanwhile misses
    /// nothing, the look being on its way here.)
    pub fn claim(&self) -> bool {
        self.0.load(Ordering::Relaxed) && self.0.swap(false, Ordering::SeqCst)
    }

    /// The caller looks at every sleeper next. Before the look, not after:
    /// a task made due during it marks this again. (The swap reads the
    /// mark, so the look sees what came before that. Nothing due, which is
    /// nearly always, costs one plain read; a mark that read misses is
    /// seen by `pending`.)
    pub fn take(&self) {
        if self.0.load(Ordering::Relaxed) {
            self.0.swap(false, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
#[path = "halted_cpus_tests.rs"]
mod tests;
