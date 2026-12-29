//! A blocking connect made before the machine has an address (#1706).
//!
//! The bare-metal network stack cannot connect without an address: its
//! `tcp_connect` fails at once (`NetError::Unreachable`, WSAENETUNREACH),
//! as a connect with no address configured does on Windows. Just after
//! the machine starts, with a cable in and DHCP still asking, a blocking
//! connect waits for the address here a while, a few milliseconds at a
//! time, without the process's lock (as `connect_waiting` waits for the
//! connection, #90), so the program's other threads go on meanwhile.
//! (The stack itself waited up to 10 s for it holding the process's
//! lock: the desktop marked the program "not responding" after 5 s.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::Duration;

use super::{fail, ApiContext, ApiOutcome, GuestMemory, WinSockState, SOCKET_ERROR, WSAEINTR};

/// WSAENETUNREACH: no route to the network (no address).
pub(super) const WSAENETUNREACH: u32 = 10051;

/// How long a blocking connect waits for the machine's first address at
/// most.
pub(super) const ADDRESS_WAIT: Duration = Duration::from_secs(10);
/// How long it sleeps between tries.
const STEP: Duration = Duration::from_millis(5);

/// What the wait asks of the machine: how long it has been, whether an
/// address may still come (a card with a link asks DHCP for one), and a
/// sleep without the process's lock. Tests give their own.
pub(super) trait Machine {
    fn elapsed(&self) -> Duration;
    fn address_coming(&self) -> bool;
    fn pause(&self, ctx: &ApiContext);
}

/// The machine OTW runs on.
pub(super) struct Running(std::time::Instant);

impl Running {
    pub(super) fn new() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Machine for Running {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
    fn address_coming(&self) -> bool {
        address_coming(&crate::win32::netcfg::cards())
    }
    fn pause(&self, ctx: &ApiContext) {
        crate::win32::slow::blocking(ctx, || std::thread::sleep(STEP));
    }
}

/// Whether an address may still come: a card with a link, its address
/// from DHCP, has none yet (none at all: no card, or no cable).
pub(super) fn address_coming(cards: &[crate::win32::netcfg::CardStatus]) -> bool {
    cards.iter().any(|card| card.link && card.dhcp && card.address.is_none())
}

/// `attempt` (a connect, made with the process's state borrowed only
/// inside it) and, while a blocking socket's fails for want of an address
/// that may still come, again after a pause without the lock, for
/// [`ADDRESS_WAIT`] at most; then the last failure (WSAENETUNREACH).
pub(super) fn connect(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    socket: u32,
    count: usize,
    machine: &dyn Machine,
    mut attempt: impl FnMut(&ApiContext, &mut dyn GuestMemory) -> Option<ApiOutcome>,
) -> Option<ApiOutcome> {
    loop {
        let outcome = attempt(ctx, memory)?;
        let unreachable = {
            let shared = ctx.shared.borrow();
            let state = shared.ext.find::<WinSockState>();
            let blocking = state.and_then(|s| s.sockets.get(&socket)).is_some_and(|entry| !entry.nonblocking);
            outcome.value == SOCKET_ERROR && blocking && state.is_some_and(|s| s.last_error == WSAENETUNREACH)
        };
        if !unreachable || machine.elapsed() >= ADDRESS_WAIT || !machine.address_coming() {
            return Some(outcome);
        }
        if crate::win32::sync::ending(ctx, memory) {
            return Some(fail(ctx.shared.borrow_mut().ext.get_mut::<WinSockState>(), WSAEINTR, count));
        }
        // (What other processes ask of this one meanwhile, #1545.)
        crate::win32::remote::serve_synced(ctx, memory);
        machine.pause(ctx);
    }
}

#[cfg(test)]
#[path = "address_wait_tests.rs"]
mod tests;
