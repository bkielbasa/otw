//! WSAGetLastError's value is each thread's own, as Microsoft documents
//! WSASetLastError ("for the current thread").
//!
//! The calls write `WinSockState::last_error`, one for the process. Around
//! each of a thread's calls that place holds the thread's value: taken in
//! before the call, kept when it returns. With one value for every thread,
//! MariaDB's listener (10.6.28) asked `AcceptEx`, another thread's call
//! succeeded, and WSAGetLastError gave 0 for the WSA_IO_PENDING: the server
//! ended itself at its second connection.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::*;

/// The threads' values that are not 0, by thread.
#[derive(Default)]
struct ThreadErrors(HashMap<u32, u32>);

/// `call`, made by the thread of `memory` with its own last error.
///
/// Always taken in, the same thread again too: a call of another thread
/// that waits writes the shared place and gives up the lock before it
/// returns (a blocking `recv` leaves WSAEWOULDBLOCK there).
pub(crate) fn own<T>(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: impl FnOnce(&mut dyn GuestMemory) -> T) -> T {
    let thread = memory.current_thread();
    {
        let mut shared = ctx.shared.borrow_mut();
        let code = shared.ext.get_mut::<ThreadErrors>().0.get(&thread).copied().unwrap_or(0);
        shared.ext.get_mut::<WinSockState>().last_error = code;
    }
    let outcome = call(memory);
    let mut shared = ctx.shared.borrow_mut();
    let code = shared.ext.get_mut::<WinSockState>().last_error;
    let errors = shared.ext.get_mut::<ThreadErrors>();
    if code == 0 {
        errors.0.remove(&thread);
    } else {
        errors.0.insert(thread, code);
    }
    outcome
}

#[cfg(test)]
#[path = "thread_error_tests.rs"]
mod tests;
