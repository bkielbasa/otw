//! What work on the kernel's objects leaves to do once their lock is let
//! go (`with`): threads to wake, security to forget, and the processes
//! another ended to stop (#2745).
//!
//! A process ended by TerminateProcess, by its job (TerminateJobObject, or
//! the last handle to a job that kills on close) or by the end of the run
//! is gone at once on Windows, whatever its threads do. Here its threads
//! end themselves: one in the program's code when its CPU is taken back,
//! one asleep in a wait when it looks again. So each that sleeps is woken.
//! Untold, it saw its end at its slow look, up to a second later, and its
//! host threads and memory stayed until then.
//!
//! A thread just going to sleep is woken too: it registers what wakes it
//! before it looks whether its process was ended (`kobj::interest`), and
//! the end is noted before its waiters are looked up. Whoever ends the
//! process may hold a lock the sleeper takes back as it wakes (its own
//! process's, ended with its job): that wake is made as the lock is let go
//! (`parker::unpark`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{notify, wake, wake_process, Kernel};

pub(super) struct Later {
    woken: Vec<(u32, u64)>,
    gone: Vec<u64>,
    ended: Vec<u32>,
}

impl Kernel {
    /// Take what is to be done without the lock.
    pub(super) fn take_later(&mut self) -> Later {
        Later { woken: self.take_woken(), gone: core::mem::take(&mut self.gone), ended: core::mem::take(&mut self.ended) }
    }
}

impl Later {
    /// Do it: the lock is let go.
    pub(super) fn make(self) {
        for &pid in &self.ended {
            // (Its CPUs are taken back from its code: on the Linux runner
            // they end there, `SystemCalls::interrupted`, #770; the
            // bare-metal kernel looks at `TERMINATIONS`.)
            crate::kernel::memory::interrupt_process(pid);
            wake_process(pid);
        }
        for (pid, key) in self.woken {
            wake(pid, key);
        }
        for id in self.gone {
            crate::win32::security::object_acl::forget(&crate::win32::security::object_acl::Object::Kernel(id));
        }
        // (One of them may wait for a change: created suspended, or in the
        // C runtime's read of a pipe.)
        if !self.ended.is_empty() {
            notify();
        }
    }
}

#[cfg(test)]
#[path = "later_tests.rs"]
mod tests;
