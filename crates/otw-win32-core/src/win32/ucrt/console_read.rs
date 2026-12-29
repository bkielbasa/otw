//! The C library's reads of a standard input that is the console (#2633).
//!
//! `fgets`, `scanf` or `fread` reads the console several times, and its
//! thread may come off the CPU in any of the reads: the call is then made
//! again from its beginning. What its reads gave so far the console keeps
//! for it (`console::calls`); here the stream is put back to where the
//! call found it, and its lock stays the thread's meanwhile, as it is a
//! thread's that waits in `fgets` on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::console::{self, calls};

/// What a call reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Stream(u64),
    Descriptor(i32),
    /// Keys, not the standard input (`_cgets_s`).
    Keys,
}

/// What the C library's `name(a)` reads, when that is the console.
pub(super) fn source(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<Source> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let source = match name {
        "fgetc" | "getc" | "fgetwc" | "getwc" | "_getw" => Source::Stream(arg(0)),
        "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" => Source::Stream(arg(1)),
        "fgets" | "fgetws" => Source::Stream(arg(2)),
        "fread" => Source::Stream(arg(3)),
        "fread_s" => Source::Stream(arg(4)),
        "getchar" | "_fgetchar" | "getwchar" | "_fgetwchar" | "gets" | "gets_s" | "_getws" | "_getws_s" => {
            if !console::reads_console(ctx) {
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
    (is_console(ctx, fd)).then_some(source)
}

/// Whether descriptor `fd` reads the console.
fn is_console(ctx: &ApiContext, fd: i32) -> bool {
    fd_of(ctx, fd) == Some(Fd::Std(0)) && console::reads_console(ctx)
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

/// `scanf` of the console through stream `file`: the fields assigned, and
/// whether a buffer was too small. It reads on, a line at a time, for as
/// long as the format asks for more, and what it does not use is the next
/// read's. None: the thread came off the CPU.
pub(super) fn scanned(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, fmt: &[u16], list: u64, wide: bool, sized: bool) -> Option<(i32, bool)> {
    let mut input: Vec<u16> = Vec::new();
    update_stream(ctx, file, |s| input.extend(core::mem::take(&mut s.pushed).iter().rev().map(|&b| u16::from(b))));
    let mut ended = false;
    loop {
        let mut starved = false;
        let (assigned, used, full) = parse::scan_on(memory, &input, fmt, list, wide, sized, &mut starved);
        if !starved || ended {
            let rest = &input[used.min(input.len())..];
            update_stream(ctx, file, |s| {
                s.eof &= rest.is_empty();
                s.pushed.extend(rest.iter().rev().map(|&u| u as u8));
            });
            return Some((assigned, full));
        }
        loop {
            let byte = stream_read(ctx, memory, file, 1).first().copied();
            if is_off(ctx, memory) {
                return None;
            }
            let Some(byte) = byte else {
                ended = true;
                break;
            };
            input.push(byte.into());
            if byte == b'\n' || !console::has_ready(ctx) {
                break;
            }
        }
    }
}
