//! A 64-bit program's `FILE` shows the fill of its stream's buffer, so
//! that `fgetc` and `ungetc` need no system call (#3030): what the
//! program's own code (`getc_native`) reads, and when it may.
//!
//! Behind the stream's lock the `FILE` has three fields of OTW's own:
//! the address of a copy of the fill in the program's memory ([`BUFFER`]),
//! the fill's length ([`END`]) and one word of 64 bits ([`WORD`]): the
//! place of the next character in its low half, the window's generation
//! in its high half. A place of [`CLOSED`] is no window.
//!
//! While a window is shown the place is the program's: its code moves it
//! with `lock cmpxchg` and OTW's own count (`StreamBuffer::taken`) is
//! old. So OTW takes every window back, the place exchanged for
//! [`CLOSED`] in one step and put down in its own buffer, at the start
//! of every call of the process ([`take_back`]), before anything of it
//! could look at a stream; and shows a stream's again only when a call
//! that was given the stream is over ([`asked`], [`call_over`]) and no
//! call into the C runtime is still running beneath it (one that called
//! the program back, which reads on: [`runtime_call`]). Every showing
//! has a new generation, so code that read the word before a window was
//! taken back fails its exchange however the place stands now, and makes
//! the call.
//!
//! Shown is the fill of a stream on a disk file of the process's own,
//! not one of the standard streams, with nothing given back by `ungetc`
//! the usual way, nothing written and waiting, neither its end nor an
//! error noted, a buffer (not `_IONBF`), and bytes for characters (not a
//! Unicode mode). The fill is text as `fgetc` answers it (CR LF and
//! Ctrl+Z are dealt with when it is read), so text mode is served as
//! binary is. Anything else stays the call. Only a 64-bit x86 program
//! has the code; a 32-bit or an ARM64 one is shown nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The bytes of a `FILE` block: the C runtime's, the stream's lock, and
/// these fields.
pub(super) const FILE_BYTES: u32 = 0x70;
/// Where the fill's copy is (32 bits).
pub(crate) const BUFFER: u32 = 0x58;
/// The fill's length (32 bits).
pub(crate) const END: u32 = 0x5C;
/// The place of the next character (low 32 bits) and the generation
/// (high 32 bits).
pub(crate) const WORD: u32 = 0x60;
const GENERATION: u32 = WORD + 4;
/// The place of a window that is not shown: beyond every fill.
pub(crate) const CLOSED: u32 = u32::MAX;
/// The longest fill shown (a `setvbuf` buffer may be far bigger).
const MOST: usize = 0x1_0000;
/// How many streams wait to be shown at most.
const ASKED: usize = 8;

/// The windows of a process.
#[derive(Debug, Default)]
pub(super) struct Windows {
    /// The streams whose `FILE` shows its fill now.
    shown: Vec<u32>,
    /// Where each stream's copy of its fill is.
    rooms: HashMap<u32, Room>,
    /// The last generation given.
    generation: u32,
    /// The streams the calls were given, to be shown when they are over.
    asked: Vec<u32>,
    /// The calls into the C runtime that are not over.
    runtime_calls: u32,
}

#[derive(Debug)]
struct Room {
    at: u32,
    size: usize,
    /// The fill it holds (`StreamBuffer::fills`); 0: none.
    fills: u32,
}

#[cfg(test)]
thread_local! {
    /// Tests: no window is shown (to compare).
    pub(crate) static OFF: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// Whether the process is one whose code reads windows.
fn served(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    shared.x64 && !shared.arm64
}

/// A new `FILE` at `file` shows nothing.
pub(super) fn new_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32) {
    forget(ctx, file);
    if memory.ptr_size() == 8 {
        let _ = memory.write_u32(file + WORD, CLOSED);
    }
}

/// The stream at `file` is closed, opened anew, or another is made there:
/// its copy of the fill goes. (The `FILE` shows nothing: this is a call.)
pub(super) fn forget(ctx: &ApiContext, file: u32) {
    let room = state(ctx, |s| {
        s.getc.shown.retain(|&shown| shown != file);
        s.getc.rooms.remove(&file)
    });
    if let Some(room) = room {
        release(ctx, room.at);
    }
}

/// Before a call of the process: every window is taken back, and each
/// stream's buffer is where the program's code left it.
pub(crate) fn take_back(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if ctx.shared.borrow().ext.find::<hooks::CrtProcessState>().is_none_or(|c| c.ucrt.getc.shown.is_empty()) {
        return;
    }
    let shown = core::mem::take(&mut ctx.shared.borrow_mut().ext.get_mut::<hooks::CrtProcessState>().ucrt.getc.shown);
    for file in shown {
        let Some(place) = close(memory, file) else { continue };
        let mut shared = ctx.shared.borrow_mut();
        let state = &mut shared.ext.get_mut::<hooks::CrtProcessState>().ucrt;
        let fills = state.getc.rooms.get(&file).map(|room| room.fills);
        if let Some(buffer) = state.buffers.get_mut(&file).filter(|buffer| Some(buffer.fills) == fills) {
            buffer.taken = (place as usize).min(buffer.read.len());
        }
    }
}

/// The window of `file` closed in one step: the place it had (None: it
/// had none). The program's code may move the place meanwhile, each time
/// by one exchange that succeeded: the next try has what it left.
fn close(memory: &mut dyn GuestMemory, file: u32) -> Option<u32> {
    let mut place = memory.read_u32(file + WORD)?;
    while place != CLOSED {
        match memory.compare_exchange_u32(file + WORD, place, CLOSED)? {
            Ok(_) => return Some(place),
            Err(found) => place = found,
        }
    }
    None
}

/// The call `name` with arguments `a` is one that was given a stream: it
/// is shown when the call is over.
pub(super) fn asked(ctx: &ApiContext, name: &str, a: &[u64]) {
    if let Some(file) = stream_lock::file_of(name, a) {
        asked_file(ctx, file);
    }
}

/// As [`asked`], of the stream at `file`.
pub(crate) fn asked_file(ctx: &ApiContext, file: u64) {
    let Some(file) = heap_block(file) else { return };
    let mut shared = ctx.shared.borrow_mut();
    if !shared.x64 || shared.arm64 {
        return;
    }
    let Some(crt) = shared.ext.find_mut::<hooks::CrtProcessState>() else { return };
    let state = &mut crt.ucrt;
    if !state.streams.contains_key(&file) || state.getc.asked.contains(&file) {
        return;
    }
    if state.getc.asked.len() == ASKED {
        state.getc.asked.remove(0);
    }
    state.getc.asked.push(file);
}

/// Whether a call into `dll` is one into the C runtime, OTW's own code
/// of which works on streams; counted until [`call_over`]. While one
/// runs, a call the program makes from inside it (the runtime called the
/// program back) shows no window: the runtime's code goes on after it.
pub(crate) fn runtime_call(ctx: &ApiContext, dll: &str) -> bool {
    let starts = |start: &str| dll.get(..start.len()).is_some_and(|text| text.eq_ignore_ascii_case(start));
    let runtime = starts("api-ms-win-crt-") || starts("ucrtbase") || starts("msvc") || starts("vcruntime") || starts("crtdll");
    if runtime {
        ctx.shared.borrow_mut().ext.get_mut::<hooks::CrtProcessState>().ucrt.getc.runtime_calls += 1;
    }
    runtime
}

/// A call of the process is over (`runtime`: what [`runtime_call`] said
/// of it): the streams the calls were given are shown, unless a call
/// into the C runtime still runs.
pub(crate) fn call_over(ctx: &ApiContext, memory: &mut dyn GuestMemory, runtime: bool) {
    let asked = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(crt) = shared.ext.find_mut::<hooks::CrtProcessState>() else { return };
        let windows = &mut crt.ucrt.getc;
        if runtime {
            windows.runtime_calls = windows.runtime_calls.saturating_sub(1);
        }
        if windows.asked.is_empty() || windows.runtime_calls != 0 {
            return;
        }
        core::mem::take(&mut windows.asked)
    };
    for file in asked {
        show(ctx, memory, file);
    }
}

/// What of the stream at `file` is to be shown, if it may be: the fill's
/// number, its length and the place.
fn fill(ctx: &ApiContext, file: u32) -> Option<(u32, usize, usize)> {
    let shared = ctx.shared.borrow();
    let state = &shared.ext.find::<hooks::CrtProcessState>()?.ucrt;
    let stream = state.streams.get(&file)?;
    let plain = stream.standard.is_none() && stream.fd > 2 && stream.pushed.is_empty() && !stream.eof && !stream.error;
    let on_file = matches!(state.fds.get(&stream.fd), Some(Fd::File(handle)) if shared.files.contains_key(handle));
    let bytes = !state.fd_text.get(&stream.fd).map(|text| text.mode).unwrap_or_default().unicode();
    let buffer = state.buffers.get(&file)?;
    let whole = buffer.write.is_empty() && !buffer.unbuffered && (1..=MOST).contains(&buffer.read.len());
    (plain && on_file && bytes && whole && !state.getc.shown.contains(&file)).then_some((buffer.fills, buffer.read.len(), buffer.taken))
}

/// Show the fill of the stream at `file`, if it may be shown.
fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32) {
    #[cfg(test)]
    if OFF.with(core::cell::Cell::get) {
        return;
    }
    if !served(ctx) || memory.ptr_size() != 8 {
        return;
    }
    let Some((fills, length, place)) = fill(ctx, file) else { return };
    let room = state(ctx, |s| s.getc.rooms.get(&file).filter(|room| room.size >= length).map(|room| (room.at, room.fills)));
    let (at, held) = match room {
        Some(room) => room,
        None => {
            // (The rooms of streams that are gone go first.)
            let gone: Vec<u32> = state(ctx, |s| s.getc.rooms.keys().copied().filter(|file| !s.streams.contains_key(file)).collect());
            for gone in gone.into_iter().chain([file]) {
                forget(ctx, gone);
            }
            let size = length.max(streambuf::INTERNAL_BUFSIZ);
            let at = alloc_grow(ctx, memory, size as u64);
            if at == 0 {
                return;
            }
            state(ctx, |s| s.getc.rooms.insert(file, Room { at, size, fills: 0 }));
            (at, 0)
        }
    };
    if held != fills {
        let bytes = state(ctx, |s| s.buffers.get(&file).map(|buffer| buffer.read.clone()));
        let Some(bytes) = bytes else { return };
        if memory.write_bytes(at, &bytes).is_none() {
            return;
        }
    }
    let generation = state(ctx, |s| {
        s.getc.generation = s.getc.generation.wrapping_add(1);
        if let Some(room) = s.getc.rooms.get_mut(&file) {
            room.fills = fills;
        }
        s.getc.generation
    });
    // The place last: until it is written the window is closed, and code
    // that read the word before fails on the generation.
    let written = memory.write_u32(file + BUFFER, at).is_some()
        && memory.write_u32(file + END, length as u32).is_some()
        && memory.write_u32(file + GENERATION, generation).is_some()
        && memory.write_u32(file + WORD, place as u32).is_some();
    if written {
        state(ctx, |s| s.getc.shown.push(file));
    }
}

/// Whether the `FILE` at `file` shows its fill now.
#[cfg(test)]
pub(crate) fn shown(ctx: &ApiContext, file: u64) -> bool {
    heap_block(file).is_some_and(|file| ctx.shared.borrow().ext.find::<hooks::CrtProcessState>().is_some_and(|c| c.ucrt.getc.shown.contains(&file)))
}
