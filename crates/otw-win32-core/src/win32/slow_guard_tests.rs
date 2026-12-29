//! A process of the headless runner whose threads run at once draws
//! without its lock, as one of the bare-metal kernel does (#2762).

use super::*;
use crate::kernel::lock::{BigLock, Hold};
use crate::kernel::syscall::SystemCalls;

#[test]
fn a_guarded_process_draws_without_its_lock_and_keeps_its_call() {
    let ctx = ApiContext::default();
    let lock = BigLock::new();
    {
        let _hold = Hold::new(&lock);
        assert!(rendering(&ctx, crate::kernel::lock::holding), "a lock nobody told of the state is kept");
    }
    ctx.guard_state(&lock);
    let _hold = Hold::new(&lock);
    ctx.shared.borrow_mut().last_error = 32;
    let state = ctx.shared.clone();
    let held = rendering(&ctx, || {
        // Another thread's call meanwhile.
        state.borrow_mut().last_error = 5;
        crate::kernel::lock::holding()
    });
    assert!(!held, "a draw");
    assert_eq!(ctx.shared.borrow().last_error, 32, "the call's own");
    let in_use = ctx.shared.borrow();
    assert!(rendering(&ctx, crate::kernel::lock::holding), "a draw with the state in use");
    drop(in_use);
}

#[test]
fn the_last_hold_of_a_process_may_outlast_its_state() {
    let ctx = ApiContext::default();
    let lock = BigLock::new();
    ctx.guard_state(&lock);
    let hold = Hold::new(&lock);
    drop(ctx);
    // (The lock asks whether the state is in use as its last hold goes.)
    drop(hold);
    assert!(!lock.held());
}
