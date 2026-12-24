//! CancelSynchronousIo of a thread, and CancelIoEx(handle, NULL), of a
//! blocking console read (#1579), as `pipe1518.c x-con-*` saw it on
//! Windows Server 2025 and 2022, 64-bit and 32-bit alike (run
//! 51346402121; each case in a process of its own with a console of its
//! own):
//!
//! - TRUE for a thread in ReadFile, ReadConsoleW, ReadConsoleA or
//!   ReadConsoleInputW of the input, line mode or not; with none under way
//!   CancelIoEx is FALSE with ERROR_NOT_FOUND.
//! - The read ends at once: ReadFile and ReadConsoleInputW FALSE with
//!   ERROR_OPERATION_ABORTED and 0 read; ReadConsoleW and ReadConsoleA
//!   TRUE, the last error ERROR_OPERATION_ABORTED, the count left as it
//!   was.
//! - The console keeps the read the call gave up (`Zombie`): it takes
//!   what comes next, and no read sees that. A text read takes the next
//!   line in line mode (with what was typed of it before the cancel:
//!   "ab" typed, cancelled, then "c" Enter, and the next ReadFile sees
//!   neither), the next characters typed otherwise; a ReadConsoleInputW
//!   the next record (of "next" Enter, the next ReadFile read "ext").
//!
//! A read notes its thread here while it waits; the canceller marks it
//! and ends its nap, and the read, looking again, gives up.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What the console still reads for a call that was cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zombie {
    /// A text read's: the next line (line mode), or the characters there
    /// (else).
    Text,
    /// ReadConsoleInput's: the next record.
    Record,
}

/// The reads waiting: process, thread, handle, cancelled, parked (it
/// looked at the input once and found nothing: it naps for more).
type Read = (u32, u32, u32, bool, bool);

static READS: std::sync::Mutex<Vec<Read>> = std::sync::Mutex::new(Vec::new());

fn reads() -> std::sync::MutexGuard<'static, Vec<Read>> {
    READS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Thread `thread` of `pid` starts a read of `handle`.
pub(super) fn begin(pid: u32, thread: u32, handle: u32) {
    let mut r = reads();
    r.retain(|x| x.0 != pid || x.1 != thread);
    r.push((pid, thread, handle, false, false));
}

/// The read of thread `thread` of `pid` found no input and naps for it.
pub(super) fn park(pid: u32, thread: u32) {
    if let Some(read) = reads().iter_mut().find(|x| x.0 == pid && x.1 == thread) {
        read.4 = true;
    }
}

/// Whether the read thread `thread` of `pid` makes was cancelled.
pub(super) fn is_cancelled(pid: u32, thread: u32) -> bool {
    reads().iter().any(|x| x.0 == pid && x.1 == thread && x.3)
}

/// The read is over, whether cancelled or not, the console keeping
/// nothing for it.
pub(super) fn leave(pid: u32, thread: u32) {
    reads().retain(|x| x.0 != pid || x.1 != thread);
}

/// The read is over: whether it was cancelled; if it was, console
/// `console` keeps `zombie` (the read it gave up).
pub(super) fn end(pid: u32, thread: u32, console: u32, zombie: Zombie) -> bool {
    let cancelled = {
        let mut r = reads();
        let cancelled = r.iter().any(|x| x.0 == pid && x.1 == thread && x.3);
        r.retain(|x| x.0 != pid || x.1 != thread);
        cancelled
    };
    if cancelled {
        with(|s| {
            if let Some(c) = s.consoles.get_mut(&console) {
                c.zombie = Some(zombie);
            }
        });
    }
    cancelled
}

/// Cancel this process's console reads of `handle` (CancelIoEx with no
/// OVERLAPPED) or of `thread` (CancelSynchronousIo): whether any waited.
pub fn cancel_reads(ctx: &ApiContext, handle: Option<u32>, thread: Option<u32>) -> bool {
    let me = pid(ctx);
    let woken: Vec<u32> = reads()
        .iter_mut()
        .filter(|x| x.0 == me && !x.3 && handle.is_none_or(|h| h == x.2) && thread.is_none_or(|t| t == x.1))
        .map(|x| {
            x.3 = true;
            x.1
        })
        .collect();
    for &thread in &woken {
        crate::win32::sync::end_nap(ctx, thread);
    }
    !woken.is_empty()
}

/// Whether thread `thread` of `pid` waits in a console read, having
/// looked at the input (a test's look for the probe's Sleep(200): what is
/// typed after it reaches a read that is waiting, not one yet to look).
#[cfg(test)]
pub(super) fn is_reading(pid: u32, thread: u32) -> bool {
    reads().iter().any(|x| x.0 == pid && x.1 == thread && !x.3 && x.4)
}

#[cfg(test)]
#[path = "cancel_tests.rs"]
mod tests;
