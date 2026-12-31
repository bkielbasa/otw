//! The character `fgetc` reads next when it waits in the stream's buffer
//! already (#2981): what `crt_getc` answers without the rest of a call.
//!
//! It is `stream_read` of one character for the one case it needs neither
//! the descriptor nor the thread's errno, with all of its conditions
//! looked at in one go.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::native::CS_OWNER;

/// The next character of the stream at `file`, taken from its buffer;
/// None, with nothing changed, unless it is a stream on a file of the
/// process's own, not one of the standard descriptors, with text of its
/// last fill left, nothing given back by `ungetc`, nothing written and
/// waiting, and no other thread has its lock.
///
/// The lock is only looked at: the character is taken in one step under
/// the process's state, so between two calls of a thread that has it
/// nothing is taken, and a thread that takes it afterwards comes after
/// this one.
pub(crate) fn waiting_character(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> Option<u8> {
    // (No stream, no lock behind it to look at: nothing of the program's
    // is read for a wrong pointer.)
    let va = heap_block(file)?;
    let on_file = {
        let shared = ctx.shared.borrow();
        let ucrt = &shared.ext.find::<hooks::CrtProcessState>()?.ucrt;
        let stream = ucrt.streams.get(&va)?;
        let plain = stream.standard.is_none() && stream.fd > 2 && stream.pushed.is_empty();
        plain && matches!(ucrt.fds.get(&stream.fd), Some(Fd::File(handle)) if shared.files.contains_key(handle))
    };
    if !on_file {
        return None;
    }
    let owner = memory.read_u32_at(stream_lock::behind(file, memory.ptr_size()) + u64::from(CS_OWNER))?;
    if owner != 0 && owner != memory.current_thread() {
        return None;
    }
    let mut shared = ctx.shared.borrow_mut();
    let buffer = shared.ext.find_mut::<hooks::CrtProcessState>()?.ucrt.buffers.get_mut(&va)?;
    if !buffer.write.is_empty() {
        return None;
    }
    buffer.take(1).first().copied()
}
