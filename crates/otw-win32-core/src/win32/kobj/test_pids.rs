//! The processes a unit test made end with the test.
//!
//! Every test's processes are in the one table of the host process, and
//! a running one keeps its slot of window handles (`Kernel::new_slot`).
//! There are 2047 slots, and the tests of a whole run left over 3000
//! processes running: tests of two processes and their windows then met
//! another test's process with the same slot, now here, now there.
//!
//! A test runs on a thread of its own, named after it, so the processes
//! the thread made end as it does. A host thread the test itself starts
//! has no such name: a program run on one may outlive it.

use super::with;
use ::std::cell::RefCell;

struct Made(Vec<u32>);

::std::thread_local! {
    static MADE: RefCell<Made> = const { RefCell::new(Made(Vec::new())) };
}

impl Drop for Made {
    fn drop(&mut self) {
        let pids = ::std::mem::take(&mut self.0);
        // On a thread of its own: this one's other thread-locals, which
        // the end of a process may ask, are going or gone.
        let ending = ::std::thread::spawn(move || {
            for pid in pids {
                with(|k| k.end(pid, 0));
            }
        });
        let _ = ending.join();
    }
}

/// Note that this thread made process `pid`.
pub(super) fn made(pid: u32) {
    if crate::unit_tests() && ::std::thread::current().name().is_some_and(|name| name.contains("::")) {
        let _ = MADE.try_with(|made| made.borrow_mut().0.push(pid));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a process made on a host thread called `name` still runs
    /// once the thread ended.
    fn left_running(name: Option<&str>) -> bool {
        let thread = ::std::thread::Builder::new();
        let thread = match name {
            Some(name) => thread.name(name.into()),
            None => thread,
        };
        let pid = thread.spawn(|| with(|k| k.new_pid(0, false))).unwrap().join().unwrap();
        let running = with(|k| k.processes.get(&pid).is_some_and(|p| p.exit.is_none()));
        with(|k| k.end(pid, 0));
        running
    }

    #[test]
    fn a_tests_processes_end_with_it_and_those_of_a_thread_it_starts_do_not() {
        assert!(!left_running(Some("win32::some::test")));
        assert!(left_running(None));
    }
}
