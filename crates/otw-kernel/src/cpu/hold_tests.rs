//! Tests of a thread held suspended on a CPU of its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::syscall::held::{count_while_waiting_for_the_lock, Serves};

/// #1572: a thread held suspended serves other processes' requests
/// (#1528) with the process's lock, and touches the subsystem's `Rc`
/// (shared by all the process's host threads, its count not atomic) only
/// with it. Cloned before the lock was taken, the held thread's count
/// changes raced the other threads' (each call clones it): a lost one
/// freed the subsystem in use, and glibc aborted on the heap in 7-16 of
/// 90 runs of `suspend_vm`.
#[test]
fn a_held_thread_touches_the_shared_subsystem_only_with_the_lock() {
    for x64 in [false, true] {
        let process = ProcessShared::new(true);
        let lock = process.lock.clone();
        let mut uc = thread_cpu(x64).unwrap();
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        let serves = Rc::new(Serves::default());
        let calls: Rc<dyn SystemCalls> = serves.clone();
        state.borrow_mut().subsystem = Some(calls.clone());
        // (This test's two, the state's one: no clone of the held thread's.)
        let seen = count_while_waiting_for_the_lock(&lock, &calls, || serve_while_held(&mut uc, &state));
        assert_eq!(seen, 3, "x64 {x64}: the held thread changed the subsystem's count without the lock");
        assert_eq!(serves.served_with_lock.get(), Some(true), "x64 {x64}: served with the lock");
        assert_eq!(Rc::strong_count(&calls), 3, "x64 {x64}: its clone is dropped");
        assert!(!lock.held(), "x64 {x64}: the lock is given back");
    }
}
