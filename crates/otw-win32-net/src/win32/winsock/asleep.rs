//! A socket call that waits where it stands sleeps until something
//! happens to a socket (#2254), as on Windows, where the thread sleeps in
//! the kernel until the network wakes it.
//!
//! `select`, WSAPoll, a blocking `recv`, `accept` or `connect`, a send
//! waiting for room and WSAGetOverlappedResult each tried their sockets
//! again after a sleep of 1 or 2 ms, 500 to 1000 looks a second for as
//! long as nothing came: an idle program's network thread never slept.
//! Now each reads the count of socket activity before it looks ([`seen`])
//! and, with nothing ready, sleeps until the count moves ([`sleep`]):
//! the system's watcher of the host sockets (`platform::net_watch`), or
//! the bare-metal kernel's network stack, moves it
//! (`kobj::socket_activity`) when data or a connection comes, a connect
//! ends, room to send comes back or the peer closes; a close or a cancel
//! by another thread of the program moves it too ([`tell`]). The sleep
//! also ends at the call's own deadline, when a thread it runs can go
//! on, and when another process asks something of this one
//! (`sync::wait_in_place`); it looks again after a second in case.
//!
//! Where nothing tells (a host without a watcher, `net_watch::told`), a
//! sleep is 2 ms at most, as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The longest sleep where socket activity is not told (ms).
const UNTOLD_MS: u64 = 2;

/// The count of socket activity: read before a waiting call looks at its
/// sockets, given to [`sleep`] after it found nothing.
pub(super) fn seen() -> u64 {
    crate::win32::kobj::socket_generation()
}

/// Sleep, without the process's lock, until there is socket activity
/// after `seen` or `deadline` (None: none) passes. The caller ran the
/// threads that could go on and found none.
pub(super) fn sleep(ctx: &ApiContext, memory: &mut dyn GuestMemory, seen: u64, deadline: Option<Instant>) {
    let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as u64);
    let left = if std::net_watch::told() { left } else { Some(left.map_or(UNTOLD_MS, |left| left.min(UNTOLD_MS))) };
    crate::win32::sync::wait_in_place(ctx, memory, &[], None, Some(seen), left);
}

/// This process changed what another thread's socket wait sees (a socket
/// closed, a call cancelled, a selection made): the waits look again.
pub(super) fn tell() {
    crate::win32::kobj::socket_activity();
}

#[cfg(test)]
#[path = "asleep_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "watch_tests.rs"]
mod watch_tests;
#[cfg(test)]
#[path = "ended_tests.rs"]
mod ended_tests;
