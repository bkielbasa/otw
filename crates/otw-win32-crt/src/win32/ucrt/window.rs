//! A 32-bit MSVCRT program's `FILE` shows what is left of its stream's
//! buffer, so that `fread` of it needs no system call (#2987).
//!
//! MSVCRT's own `fread` copies from the buffer in the program's memory.
//! OTW's was a system call each time: GNU ld reads its objects and import
//! libraries a few bytes at a time (1.59 million calls for a hello world,
//! all but 13,000 of them of 16 bytes or less).
//!
//! After a call on a stream of a file with nothing waiting to be written,
//! what is left of the fill is put in the program's memory and `_ptr`, `_cnt` and
//! `_base` of the `FILE` say where, as MSVCRT's do. The import's code
//! (`msvcrt::leaf_native`) takes from there; anything it cannot serve is the
//! call as before. Before a call that is given the `FILE`, what the code
//! took is put down in OTW's own buffer, and the `FILE` shows nothing until
//! the call is over. (A write is such a call, so it finds the stream where
//! the program is; `ld` reads its own output, open for update, two bytes at
//! a time.)
//!
//! The code takes no lock. Only the thread named at [`OWNER`] uses it, and
//! a stream a second thread has a call on shows nothing from then on. The
//! thread is named by its information block's address (`fs:[0x18]`): a
//! program told it runs on Windows 9x, as one marked for Windows 4.0 is
//! (GCC's tools), has no thread id in that block.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The `FILE`'s fields, a 32-bit MSVCRT's.
const PTR: u32 = 0;
const COUNT: u32 = 4;
const BASE: u32 = 8;
/// Where OTW names the thread whose code may take from the buffer (its
/// information block's address; 0: none), past the stream's lock.
pub(crate) const OWNER: u32 = 0x40;

/// A stream's buffer in the program's memory.
#[derive(Debug)]
pub(super) struct Window {
    at: u32,
    size: usize,
    /// The fill it holds (`StreamBuffer::fills`); 0: none.
    fills: u32,
    /// The thread it was first made for.
    thread: u32,
    /// A second thread had a call on the stream: it is shown no more.
    shared: bool,
    /// The `FILE` shows it now.
    shown: bool,
}

/// Before an MSVCRT call with stack slots `args`: what the program's code
/// took from the buffers of the streams among them.
pub(crate) fn absorb(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) {
    let thread = memory.current_thread();
    for &file in args {
        let shown = state(ctx, |s| {
            let window = s.windows.get_mut(&file)?;
            window.shared |= window.thread != thread;
            core::mem::take(&mut window.shown).then_some(window.fills)
        });
        let Some(fills) = shown else { continue };
        let count = memory.read_u32(file + COUNT).unwrap_or(0) as i32;
        let _ = memory.write_u32(file + OWNER, 0);
        let _ = memory.write_u32(file + COUNT, 0);
        state(ctx, |s| {
            if let Some(buffer) = s.buffers.get_mut(&file).filter(|b| b.fills == fills) {
                // (Below 0: a program's own `getc` macro at the end.)
                buffer.taken = buffer.read.len() - (count.max(0) as usize).min(buffer.read.len());
            }
        });
    }
}

/// After the call: each of those streams shows what is left of its fill,
/// if it may.
pub(crate) fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) {
    let thread = memory.current_thread();
    // (0: a runner that cannot say shows nothing.)
    let teb = memory.thread_teb(thread).unwrap_or(0) as u32;
    for &file in args {
        // (A stream that is gone: its window too.)
        if state(ctx, |s| s.windows.contains_key(&file) && !s.streams.contains_key(&file)) {
            forget(ctx, file);
            continue;
        }
        let Some(stream) = stream(ctx, u64::from(file)) else { continue };
        if teb == 0 || stream.standard.is_some() || !stream.pushed.is_empty() || !buffered(ctx, u64::from(file), &stream) {
            continue;
        }
        let wanted = state(ctx, |s| {
            let buffer = s.buffers.get(&file).filter(|b| b.write.is_empty() && !b.unbuffered && b.left() > 0)?;
            let window = s.windows.get(&file);
            if window.is_some_and(|w| w.shared || w.thread != thread) {
                return None;
            }
            let held = window.filter(|w| w.fills == buffer.fills);
            let room = window.filter(|w| w.size >= buffer.read.len()).map(|w| w.at);
            Some((buffer.fills, buffer.taken, buffer.left(), room, held.is_none().then(|| buffer.read.clone()), buffer.read.len()))
        });
        let Some((fills, taken, left, room, bytes, length)) = wanted else { continue };
        let at = match room {
            Some(at) => at,
            None => {
                forget(ctx, file);
                let size = length.max(streambuf::INTERNAL_BUFSIZ);
                let at = alloc_grow(ctx, memory, size as u64);
                if at == 0 {
                    continue;
                }
                state(ctx, |s| s.windows.insert(file, Window { at, size, fills: 0, thread, shared: false, shown: false }));
                at
            }
        };
        if let Some(bytes) = bytes {
            if memory.write_bytes(at, &bytes).is_none() {
                continue;
            }
        }
        let _ = memory.write_u32(file + PTR, at + taken as u32);
        let _ = memory.write_u32(file + COUNT, left as u32);
        let _ = memory.write_u32(file + BASE, at);
        let _ = memory.write_u32(file + OWNER, teb);
        state(ctx, |s| {
            if let Some(window) = s.windows.get_mut(&file) {
                window.fills = fills;
                window.shown = true;
            }
        });
    }
}

/// The stream at `file` is closed, or another is made there.
pub(super) fn forget(ctx: &ApiContext, file: u32) {
    if let Some(window) = state(ctx, |s| s.windows.remove(&file)) {
        release(ctx, window.at);
    }
}
