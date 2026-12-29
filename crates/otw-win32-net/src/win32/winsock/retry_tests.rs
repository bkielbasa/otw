//! A connect the host found in use while the bound port's last connection
//! closes is tried again after pauses made without the process's lock,
//! for `CLOSING` at most (#1736). The clock is the test's: a pause moves
//! it on by a step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::Cell;

use super::*;
use super::super::{fail, WSAEADDRINUSE};
use crate::win32::nt6::testing::Sparse;

/// A clock a pause (made through `slow::blocking`, as the machine's is)
/// moves on by `step`.
pub(in super::super) struct Steps {
    now: Cell<Duration>,
    step: Duration,
    pub(in super::super) pauses: Cell<u32>,
}

impl Steps {
    pub(in super::super) fn new(step: Duration) -> Self {
        Self { now: Cell::new(Duration::ZERO), step, pauses: Cell::new(0) }
    }
}

impl Clock for Steps {
    fn elapsed(&self) -> Duration {
        self.now.get()
    }
    fn pause(&self, ctx: &ApiContext, _: Duration) {
        crate::win32::slow::blocking(ctx, || ());
        self.now.set(self.now.get() + self.step);
        self.pauses.set(self.pauses.get() + 1);
    }
}

/// A connect failing (`closing`: because the host still has the port's
/// last connection) until `fails` tries were made, then succeeding.
fn attempt(tries: &Cell<u32>, fails: u32, closing: bool) -> impl FnMut(&ApiContext, &mut dyn GuestMemory) -> Option<ApiOutcome> + '_ {
    move |ctx, _| {
        tries.set(tries.get() + 1);
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<WinSockState>();
        if tries.get() > fails {
            state.closing = false;
            return Some(ApiOutcome::new(0, 3));
        }
        state.closing = closing;
        Some(fail(state, WSAEADDRINUSE, 3))
    }
}

#[test]
fn a_connect_the_host_has_closing_is_tried_again_without_the_lock() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "connect");
    let clock = Steps::new(Duration::from_millis(100));
    let tries = Cell::new(0);
    let outcome = connect(&ctx, &mut memory, &clock, attempt(&tries, 3, true)).unwrap();
    assert_eq!((outcome.value, tries.get(), clock.pauses.get()), (0, 4, 3), "connected on the fourth try");
    assert_eq!(crate::win32::slow::take_released(), [true; 3], "each pause without the lock");
}

#[test]
fn a_connect_the_host_has_closing_gives_up_after_closing() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "connect");
    let clock = Steps::new(Duration::from_millis(500));
    let tries = Cell::new(0);
    let outcome = connect(&ctx, &mut memory, &clock, attempt(&tries, u32::MAX, true)).unwrap();
    // Tried at 0, 0.5, 1 and 1.5 s and at 2 s, the last.
    assert_eq!((outcome.value, tries.get(), clock.pauses.get()), (SOCKET_ERROR, 5, 4));
    assert_eq!(ctx.shared.borrow().ext.find::<WinSockState>().map(|s| s.last_error), Some(WSAEADDRINUSE));
    assert_eq!(crate::win32::slow::take_released(), [true; 4]);
}

#[test]
fn another_failure_is_not_tried_again() {
    // WSAEADDRINUSE of Windows' own (the pair in use, `binds`), or any
    // other error: at once.
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let clock = Steps::new(Duration::from_millis(100));
    let tries = Cell::new(0);
    let outcome = connect(&ctx, &mut memory, &clock, attempt(&tries, u32::MAX, false)).unwrap();
    assert_eq!((outcome.value, tries.get(), clock.pauses.get()), (SOCKET_ERROR, 1, 0));
}

#[test]
fn until_breaks_with_the_attempts_value() {
    let ctx = ApiContext::default();
    let clock = Steps::new(Duration::from_millis(1));
    let mut memory = Sparse::new(4);
    let value = until(&ctx, &mut memory, &clock, STEP, |_, waited| if waited < Duration::from_millis(2) { ControlFlow::Continue(()) } else { ControlFlow::Break(7) });
    assert_eq!((value, clock.pauses.get()), (7, 2));
}

#[test]
fn what_another_process_asks_is_answered_between_the_tries() {
    let ctx = ApiContext::default();
    let pid = crate::win32::remote::testing::a_process(&ctx);
    let asked = crate::win32::remote::testing::ask_from_another(pid);
    let clock = Steps::new(Duration::from_millis(1));
    // Tried until the asker has its answer, or has given up.
    let answered = until(&ctx, &mut Sparse::new(4), &clock, STEP, |_, _| match asked.answered() {
        Some(answered) => ControlFlow::Break(answered),
        None => ControlFlow::Continue(()),
    });
    assert!(answered);
    crate::win32::remote::close(pid);
}
