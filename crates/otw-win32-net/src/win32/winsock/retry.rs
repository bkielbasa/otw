//! A connect from a bound port tried again while the host still has the
//! port's last connection to the same peer (closing: the peer's ACK of
//! its end not yet taken, as after DisconnectEx(TF_REUSE_SOCKET) on a
//! loaded host; macOS says EADDRINUSE). The pauses between the tries are
//! made without the process's lock, so the program's other threads go on
//! meanwhile (#1736: they waited up to 2 s, 1 s for a reused socket's
//! ConnectEx, behind the lock). The clock is the caller's: tests give
//! their own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::ops::ControlFlow;
use std::time::Duration;

use super::{ApiContext, ApiOutcome, GuestMemory, WinSockState, SOCKET_ERROR};

/// How long a connect the host found in use (its last connection closing)
/// is tried again at most, and how often.
pub(super) const CLOSING: Duration = Duration::from_secs(2);
const STEP: Duration = Duration::from_millis(5);

/// How long it has been, and a sleep without the process's lock.
pub(super) trait Clock {
    fn elapsed(&self) -> Duration;
    fn pause(&self, ctx: &ApiContext, step: Duration);
}

/// The machine's clock.
pub(super) struct Running(std::time::Instant);

impl Running {
    pub(super) fn new() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for Running {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
    fn pause(&self, ctx: &ApiContext, step: Duration) {
        crate::win32::slow::blocking(ctx, move || std::thread::sleep(step));
    }
}

/// `attempt` (given how long it has been) until it breaks, a pause of
/// `step` without the lock between the tries, before which what other
/// processes asked of this one is answered (#1545). `attempt` borrows the
/// process's state only inside itself.
pub(super) fn until<T>(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    clock: &dyn Clock,
    step: Duration,
    mut attempt: impl FnMut(&mut dyn GuestMemory, Duration) -> ControlFlow<T>,
) -> T {
    loop {
        match attempt(memory, clock.elapsed()) {
            ControlFlow::Break(value) => return value,
            ControlFlow::Continue(()) => {
                crate::win32::remote::serve_synced(ctx, memory);
                clock.pause(ctx, step);
            }
        }
    }
}

/// Whether the connect just made failed because the host still had the
/// bound port's last connection to the peer (`connect_bound`).
pub(super) fn closing(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().ext.find::<WinSockState>().is_some_and(|state| state.closing)
}

/// `attempt` (a connect) and, while it fails because the host still has
/// the bound port's last connection to the peer, again after a pause
/// without the lock, for [`CLOSING`] at most.
pub(super) fn connect(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    clock: &dyn Clock,
    mut attempt: impl FnMut(&ApiContext, &mut dyn GuestMemory) -> Option<ApiOutcome>,
) -> Option<ApiOutcome> {
    until(ctx, memory, clock, STEP, |memory, waited| {
        let outcome = attempt(ctx, memory);
        let again = outcome.as_ref().is_some_and(|outcome| outcome.value == SOCKET_ERROR) && closing(ctx) && waited < CLOSING && !crate::win32::sync::ending(ctx, memory);
        if again { ControlFlow::Continue(()) } else { ControlFlow::Break(outcome) }
    })
}

#[cfg(test)]
#[path = "retry_tests.rs"]
pub(super) mod tests;
