//! The writes OTW itself makes into a pipe for a program (#1581): its C
//! runtime's (`_write`, `fwrite`, `fputs`, `printf`, `fflush` of a stream
//! on a pipe, msvcrt's and the UCRT's alike) and a pseudo console's
//! (ConPTY: what a program attached to it writes to its console, sent to
//! its output pipe as text). On Windows both are plain WriteFile calls:
//! the runtime's `_write` calls it, and conhost writes the screen's text
//! into the output pipe with it. So they wait as a blocking WriteFile
//! waits (`quota`, #1542): once more is unread than the reader's buffer
//! holds, until the reader takes enough of it; the reader closing ends
//! one with ERROR_BROKEN_PIPE; a PIPE_NOWAIT pipe with no room takes
//! nothing; a message pipe's write is one message. They used to put
//! everything into the pipe at once, without bound, and a writer never
//! noticed its reader was slow or gone.
//!
//! The write is made by [`quota::put`], WriteFile's own. The call cannot
//! come off the CPU to be made again, as WriteFile's does (a C runtime
//! call may have written part of what it was asked for already: a stream
//! flushing its buffer and then the rest), so it waits where it is: for
//! the change the read that makes room makes (`kobj::wait_change`, the
//! process's lock let go), the other threads of its process given their
//! turns first (one of them may be the reader), what other processes ask
//! of this one served (`quota::wait_here`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::quota::{self, Put};
use super::*;
use crate::win32::kobj::Stalled;

/// Write `bytes` to pipe end `handle` of this process as WriteFile with
/// no OVERLAPPED writes it, waiting for room: how many went, or the
/// error (ERROR_BROKEN_PIPE the reader closing while it waited,
/// ERROR_NO_DATA it was gone before, ERROR_OPERATION_ABORTED cancelled
/// or the process ending). None when `handle` is not a pipe end.
pub fn write_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, bytes: &[u8]) -> Option<Result<usize, u32>> {
    let end = pipe_end(ctx, handle)?;
    let stalled = Stalled { pid: pid(ctx), thread: memory.current_thread(), handle, blocking: true, ..Stalled::default() };
    Some(write_end_waiting(ctx, memory, end, bytes, stalled))
}

/// A pseudo console's output: `bytes` into its pipe end `output` (a
/// handle of process `owner`, the one that made it), written by a program
/// attached to it. Its write waits as conhost's does on Windows: the
/// program's WriteConsole or WriteFile waits with it. The write is the
/// console's, not the program's own I/O: it is filed under the console's
/// owner, so the program's CancelSynchronousIo or CancelIoEx does not
/// end it, nor its ending take back what it wrote; the owner's ending
/// does. None when `output` is not a pipe end.
pub fn pseudo_console_write(ctx: &ApiContext, memory: &mut dyn GuestMemory, owner: u32, output: u32, bytes: &[u8]) -> Option<Result<usize, u32>> {
    let end = kobj::with(|k| match k.get(owner, output) {
        Some(kobj::Object::PipeEnd { pipe, side }) => Some((*pipe, *side)),
        _ => None,
    })?;
    let stalled = Stalled { pid: owner, thread: memory.current_thread(), handle: output, blocking: false, ..Stalled::default() };
    Some(write_end_waiting(ctx, memory, end, bytes, stalled))
}

/// The same with nobody to wait: what has no room yet stays in the pipe
/// until it is read (a pseudoconsole's first words, sent before its
/// program runs, #2230).
pub fn pseudo_console_post(owner: u32, output: u32, bytes: &[u8]) {
    let end = kobj::with(|k| match k.get(owner, output) {
        Some(kobj::Object::PipeEnd { pipe, side }) => Some((*pipe, *side)),
        _ => None,
    });
    if let Some(end) = end {
        let stalled = Stalled { pid: owner, thread: 0, handle: output, blocking: false, ..Stalled::default() };
        let _ = quota::put(end, bytes, stalled);
    }
}

/// What is in a pseudoconsole's input pipe, read from its end (`pipe`,
/// `side`); nothing when it is empty or its writer is gone (#2230).
pub fn pseudo_console_read((pipe, side): (u64, usize)) -> Vec<u8> {
    match take(pipe, side, 0x1_0000, false) {
        Some(Ok(taken)) => taken.bytes,
        _ => Vec::new(),
    }
}

/// The write and its wait.
fn write_end_waiting(ctx: &ApiContext, memory: &mut dyn GuestMemory, (pipe, side): (u64, usize), bytes: &[u8], stalled: Stalled) -> Result<usize, u32> {
    let to = 1 - side;
    let id = match quota::put((pipe, side), bytes, stalled)? {
        Put::Done(written) => return Ok(written),
        Put::Waits(id) => id,
    };
    loop {
        // (Taken before the look: a read after it moves it, and the wait
        // ends at once.)
        let generation = kobj::generation();
        if let Some(outcome) = quota::look(pipe, to, id) {
            return outcome.map(|()| bytes.len());
        }
        // The process's other threads have their turns: one of them may
        // be the reader (on bare metal each runs on its own and this does
        // nothing); then it looks again soon, for their next turns.
        let others = !memory.waiting_threads().is_empty();
        if others {
            sync::slice_ended(ctx, memory);
            if let Some(outcome) = quota::look(pipe, to, id) {
                return outcome.map(|()| bytes.len());
            }
        }
        let timeout = if others { std::time::Duration::from_millis(1) } else { quota::FALLBACK };
        if !quota::wait_here(ctx, memory, (pipe, to), id, generation, timeout) {
            return Err(ERROR_OPERATION_ABORTED);
        }
    }
}

#[cfg(test)]
#[path = "runtime_write_tests.rs"]
mod tests;
