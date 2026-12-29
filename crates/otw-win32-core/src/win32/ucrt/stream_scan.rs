//! fscanf of a buffered file: the stream's text given to the scan fill by
//! fill, and what the scan left put back where it was taken from, the
//! stream's buffer.
//!
//! Reading the whole file and seeking back by the characters left over
//! lands past them in text mode, where a line's end is one character read
//! and two in the file: MariaDB's second `fscanf("%u,%u")` of its
//! buffer pool dump started lines further on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// How much text after what the scan used shows that it needs no more.
const AHEAD: usize = 32;

/// `scan` (its input's answer: assigned, characters used, full) on the
/// text `file` has next: assigned and full.
pub(super) fn scan_buffered(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, mut scan: impl FnMut(&mut dyn GuestMemory, &[u16]) -> (i32, usize, bool)) -> (i32, bool) {
    let Some(before) = stream(ctx, file) else { return (-1, false) };
    let pushed = before.pushed.len();
    let handle = match fd_of(ctx, before.fd) {
        Some(Fd::File(handle)) => handle,
        _ => 0,
    };
    let at_end = || crt::seek_file(ctx, handle, 0, 1).is_some_and(|at| crt::file_size(ctx, handle).is_some_and(|end| at >= end));
    let mut input: Vec<u16> = Vec::new();
    let (assigned, used, full) = loop {
        // (An empty buffer is filled for one byte, then the rest taken.)
        let left = with_buffer(ctx, file, |b| b.left()).max(1);
        let chunk = stream_read(ctx, memory, file, left);
        input.extend(chunk.iter().map(|&b| u16::from(b)));
        let answer = scan(memory, &input);
        // (At the file's end a character left over is where the scan
        // stopped: a fill now would only empty the buffer it is kept in.)
        let stopped = answer.1 < input.len() && with_buffer(ctx, file, |b| b.left()) == 0 && at_end();
        if chunk.is_empty() || answer.1 + AHEAD <= input.len() || stopped {
            break answer;
        }
    };
    let back = input.len() - used.min(input.len());
    if back != 0 {
        let from_buffer = input.len().saturating_sub(pushed);
        let rewound = with_buffer(ctx, file, |b| {
            let rewound = back.min(b.taken).min(from_buffer);
            b.taken -= rewound;
            rewound
        });
        // (What an earlier fill held, or ungetc gave: to be read again
        // first, the last of it pushed first.)
        let kept: Vec<u8> = input[used..input.len() - rewound].iter().rev().map(|&c| c as u8).collect();
        update_stream(ctx, file, |s| {
            s.pushed.extend_from_slice(&kept);
            s.eof = false;
        });
    }
    (assigned, full)
}

#[cfg(test)]
#[path = "stream_scan_tests.rs"]
mod tests;
