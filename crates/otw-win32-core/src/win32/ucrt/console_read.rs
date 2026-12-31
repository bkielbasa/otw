//! The C library's reads of the console (#2633) and of pipes (#2678).
//!
//! `fgets`, `scanf` or `fread` reads its source several times, and its
//! thread may come off the CPU in any of the reads: the call is then made
//! again from its beginning. What its reads gave so far is kept for it
//! (`console_base::calls`); here the stream is put back to where the
//! call found it, and its lock stays the thread's meanwhile, as it is a
//! thread's that waits in `fgets` on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::console_base::{calls};

/// What a call reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Stream(u64),
    Descriptor(i32),
    /// Keys, not the standard input (`_cgets_s`).
    Keys,
}

/// What the C library's `name(a)` reads, when that is the console or a pipe.
pub(super) fn source(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<Source> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let source = match name {
        "fgetc" | "getc" | "fgetwc" | "getwc" | "_getw" => Source::Stream(arg(0)),
        "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" => Source::Stream(arg(1)),
        "fgets" | "fgetws" => Source::Stream(arg(2)),
        "fread" => Source::Stream(arg(3)),
        "fread_s" => Source::Stream(arg(4)),
        "getchar" | "_fgetchar" | "getwchar" | "_fgetwchar" | "gets" | "gets_s" | "_getws" | "_getws_s" => {
            if !is_console(ctx, 0) && !is_pipe_fd(ctx, 0) {
                return None;
            }
            Source::Stream(answer(ctx, memory, "__acrt_iob_func", &[0]))
        }
        "_read" => Source::Descriptor(arg(0) as i32),
        "_cgets_s" => return Some(Source::Keys),
        _ => return None,
    };
    let fd = match source {
        Source::Stream(file) => stream(ctx, file)?.fd,
        Source::Descriptor(fd) => fd,
        Source::Keys => return Some(source),
    };
    (is_console(ctx, fd) || is_pipe_fd(ctx, fd)).then_some(source)
}

/// Whether descriptor `fd` reads the console.
fn is_console(ctx: &ApiContext, fd: i32) -> bool {
    fd_of(ctx, fd) == Some(Fd::Std(0)) && crate::win32::dlls::registry::console().reads_console(ctx)
}

/// Whether descriptor `fd` reads an end of a pipe.
fn is_pipe_fd(ctx: &ApiContext, fd: i32) -> bool {
    matches!(fd_of(ctx, fd), Some(Fd::File(handle)) if crate::win32::ipc::is_pipe_end(ctx, handle))
}

/// Read up to `length` raw bytes of pipe end `handle`, coming off the CPU
/// when nothing is in it yet (`no_wait`: take nothing when empty, as after
/// a byte already in `FdText::ahead`), and keeping what each read gave so
/// a call made again replays it (`calls`, #1913, #2231, #2678).
pub(super) fn read_pipe(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, length: usize, no_wait: bool) -> Option<Vec<u8>> {
    if length == 0 || is_off(ctx, memory) {
        return Some(Vec::new());
    }
    let thread = memory.current_thread();
    if let Some(calls::Got::Bytes(bytes)) = calls::again(ctx, thread) {
        return bytes;
    }
    if no_wait && !crate::win32::ipc::pipe_holds(ctx, handle, 1) {
        calls::took(ctx, thread, calls::Got::Bytes(Some(Vec::new())));
        return Some(Vec::new());
    }
    if crate::win32::ipc::pipe_read_waits(ctx, handle) && crate::win32::ipc::off_cpu_for_read(ctx, memory, handle) {
        return Some(Vec::new());
    }
    let bytes = crt::read_file(ctx, memory, handle, length);
    calls::took(ctx, thread, calls::Got::Bytes(bytes.clone()));
    bytes
}

/// Whether the calling thread is off the CPU: the call it is in ends at
/// once and is made again, whatever it answers.
pub(super) fn is_off(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    ctx.shared.borrow().sync.waits_for_thread(memory.current_thread())
}

/// Carry out `work`, the function `name` that reads `source`, with its
/// stream's lock `held`.
pub(super) fn whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, source: Source, held: Option<stream_lock::Lock>, work: impl FnOnce(&mut dyn GuestMemory) -> Option<ApiOutcome>) -> Option<ApiOutcome> {
    let (file, fd) = match source {
        Source::Stream(file) => (Some(file), stream(ctx, file).map(|s| s.fd)),
        Source::Descriptor(fd) => (None, Some(fd)),
        Source::Keys => (None, None),
    };
    let found = file.and_then(|file| Some((file, stream(ctx, file)?, with_buffer(ctx, file, |b| b.clone()))));
    let text = fd.map(|fd| (fd, state(ctx, |s| s.fd_text.get(&fd).copied())));
    // (Not the other arguments: some callers pass a list of their own
    // making, another one each time.)
    let told = [file.unwrap_or(0), fd.map_or(u64::MAX, |fd| fd as u64)];
    let mut again = false;
    let (outcome, left) = calls::whole(ctx, memory, name, &told, |memory, made_again| {
        again = made_again;
        work(memory)
    });
    if left == calls::Left::OffCpu {
        if let Some((file, before, buffer)) = found {
            update_stream(ctx, file, |s| *s = before);
            with_buffer(ctx, file, |b| *b = buffer);
        }
        if let Some((fd, before)) = text {
            state(ctx, |s| match before {
                Some(before) => s.fd_text.insert(fd, before),
                None => s.fd_text.remove(&fd),
            });
        }
    }
    // The lock taken before the thread came off the CPU stayed taken, and
    // the call made again took it once more.
    if again {
        stream_lock::end(ctx, memory, held);
    }
    if left == calls::Left::Done {
        stream_lock::end(ctx, memory, held);
    }
    outcome
}

/// `scanf` of the console or a pipe through stream `file`: the fields
/// assigned, and whether a buffer was too small. It reads on for as long
/// as the format asks for more, and what it does not use is the next
/// read's. None: the thread came off the CPU.
pub(super) fn scanned(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, fmt: &[u16], list: u64, wide: bool, sized: bool, point: u8) -> Option<(i32, bool)> {
    let on_console = stream(ctx, file).is_some_and(|s| is_console(ctx, s.fd));
    let mut input: Vec<u16> = Vec::new();
    update_stream(ctx, file, |s| input.extend(core::mem::take(&mut s.pushed).iter().rev().map(|&b| u16::from(b))));
    let mut ended = false;
    loop {
        let mut starved = false;
        let (assigned, used, full) = parse::scan_on(memory, &input, fmt, list, wide, sized, point, &mut starved);
        if !starved || ended {
            let rest = &input[used.min(input.len())..];
            update_stream(ctx, file, |s| {
                s.eof &= rest.is_empty();
                s.pushed.extend(rest.iter().rev().map(|&u| u as u8));
            });
            return Some((assigned, full));
        }
        #[cfg(test)]
        SCANNED.with(|s| s.set(s.get() + input.len()));
        // The byte the format needs, and what is there already of a
        // pipe's: more the longer the input, whose scan begins anew.
        let more = if input.len() < 64 { 0 } else { (input.len() / 2).min(MOST_AHEAD) };
        let mut taken = 0;
        loop {
            let byte = stream_read(ctx, memory, file, 1).first().copied();
            if is_off(ctx, memory) {
                return None;
            }
            let Some(byte) = byte else {
                // (A Ctrl+Z past what the format needs so far: the end is
                // found again when it is needed.)
                ended = on_console || taken == 0;
                if !ended {
                    update_stream(ctx, file, |s| s.eof = false);
                }
                break;
            };
            input.push(byte.into());
            taken += 1;
            let go_on = if on_console { byte != b'\n' && crate::win32::dlls::registry::console().has_ready(ctx) } else { taken <= more && byte_is_there(ctx, memory, file) };
            if !go_on {
                break;
            }
        }
    }
}

/// The most `scanned` reads of a pipe past the byte it needs: what the
/// format does not use of it goes back into the stream.
const MOST_AHEAD: usize = 4096;

/// Whether the next byte of `file`, a stream of a pipe, is read without a
/// wait: one this call read before it came off the CPU, one in the
/// stream's buffer, or one in the pipe with another behind it (a text-mode
/// read that ends in a CR looks at the byte after it).
fn byte_is_there(ctx: &ApiContext, memory: &dyn GuestMemory, file: u64) -> bool {
    if calls::made_before(ctx, memory.current_thread()) {
        return true;
    }
    let Some(stream) = stream(ctx, file) else { return false };
    let fill = if buffered(ctx, file, &stream) {
        let (left, size) = with_buffer(ctx, file, |b| (b.left(), b.fill_size()));
        if left > 0 {
            return true;
        }
        size
    } else {
        1
    };
    matches!(fd_of(ctx, stream.fd), Some(Fd::File(handle)) if crate::win32::ipc::pipe_holds(ctx, handle, fill as u32 + 1))
}

#[cfg(test)]
std::thread_local! {
    /// The units `scanned` had its formats go over again (#2678).
    pub(super) static SCANNED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}
