//! What the handle of a pipe end may do (#2495, #2350). As measured on
//! Windows (`scripts/windows-oracle/pipe2495.c acc`, Server 2025 and 2022,
//! x64 and x86 alike; `testdata/pipe2495-acc-windows.txt`):
//!
//! - A server end has what its open mode says ([`of_server`]):
//!   PIPE_ACCESS_INBOUND reads (0x120089), PIPE_ACCESS_OUTBOUND writes
//!   (0x120116), PIPE_ACCESS_DUPLEX both (0x12019F), with WRITE_DAC or
//!   WRITE_OWNER if the mode has them (FILE_FLAG_FIRST_PIPE_INSTANCE is
//!   the same bit as the latter).
//! - A client end has what CreateFile asked for, as a file's handle has
//!   (`sync::access::on_open_file`). One that asks for FILE_READ_DATA of
//!   an inbound pipe, or FILE_WRITE_DATA of an outbound one, however it
//!   names it (GENERIC_ALL, MAXIMUM_ALLOWED), is refused with
//!   ERROR_ACCESS_DENIED ([`refuses`]).
//! - A copy has what DuplicateHandle asked for, no more than its source.
//! - A call its handle has not the right for fails with
//!   ERROR_ACCESS_DENIED, whatever state the pipe is in ([`call`]); a read's
//!   or a write's count is 0. So a client that only reads cannot set the
//!   read mode of its end (it needs FILE_WRITE_ATTRIBUTES), and a server
//!   that only writes cannot ask what its own pipe is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::ntfile::query;
use crate::win32::sync::access;

const PIPE_ACCESS_INBOUND: u32 = 1;
const PIPE_ACCESS_OUTBOUND: u32 = 2;
/// What a server end that reads has, and one that writes: with
/// READ_CONTROL and SYNCHRONIZE (a server that only writes has no
/// FILE_READ_ATTRIBUTES, a client that asks for GENERIC_WRITE does).
const READS: u32 = 0x12_0089;
const WRITES: u32 = 0x12_0116;
/// WRITE_DAC | WRITE_OWNER: an open mode may ask for them.
const SECURITY: u32 = 0xC_0000;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const FILE_WRITE_ATTRIBUTES: u32 = 0x100;

/// What the server end made with `open_mode` may do.
pub(super) fn of_server(open_mode: u32) -> u32 {
    let mut granted = open_mode & SECURITY;
    if open_mode & PIPE_ACCESS_INBOUND != 0 {
        granted |= READS;
    }
    if open_mode & PIPE_ACCESS_OUTBOUND != 0 {
        granted |= WRITES;
    }
    granted
}

/// Whether a pipe whose server's open mode is `open_mode` refuses a client
/// that asks for `desired`.
pub(super) fn refuses(open_mode: u32, desired: u32) -> bool {
    let granted = access::on_open_file(desired);
    let reads = open_mode & PIPE_ACCESS_OUTBOUND == 0 && granted & access::FILE_READ_DATA != 0;
    let writes = open_mode & PIPE_ACCESS_INBOUND == 0 && granted & access::FILE_WRITE_DATA != 0;
    reads || writes
}

/// DuplicateHandle's grant for a copy of `source`'s pipe end `handle`, as
/// a file's (`access::on_duplicate_file`); None: no pipe end.
pub(super) fn of_copy(source: u32, handle: u32, desired: u32, options: u32) -> Option<Result<u32, u32>> {
    let granted = kobj::with(|k| {
        let Some(&Object::PipeEnd { pipe, side }) = k.get(source, handle) else { return None };
        let anonymous = k.pipes.get(&pipe).is_some_and(|p| p.name.is_empty());
        Some(k.file_access(source, handle).unwrap_or(match (anonymous, side) {
            (true, 0) => query::ANONYMOUS_READ,
            (true, _) => query::ANONYMOUS_WRITE,
            _ => READS | WRITES,
        }))
    })?;
    Some(access::on_duplicate_file(granted, desired, options))
}

/// The rights call `name` needs of a pipe end, `a` its arguments.
fn needed(name: &str, a: &[u64]) -> u32 {
    match name {
        "ReadFile" | "PeekNamedPipe" => access::FILE_READ_DATA,
        "WriteFile" | "FlushFileBuffers" => access::FILE_WRITE_DATA,
        "TransactNamedPipe" => access::FILE_READ_DATA | access::FILE_WRITE_DATA,
        "GetNamedPipeInfo" | "GetNamedPipeHandleStateA" | "GetNamedPipeHandleStateW" => FILE_READ_ATTRIBUTES,
        // (Nothing to set: TRUE, whatever the handle.)
        "SetNamedPipeHandleState" if a.iter().skip(1).any(|&at| at != 0) => FILE_WRITE_ATTRIBUTES,
        _ => 0,
    }
}

/// A call whose pipe end has not the right it needs, refused; None: it has
/// it, or this is no such call.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let needed = needed(name, a);
    if needed == 0 {
        return None;
    }
    let handle = a.first().copied().unwrap_or(0) as u32;
    // (A file's read or write goes on at once.)
    pipe_end(ctx, handle)?;
    if needed & !query::pipe_access(ctx, handle)? == 0 {
        return None;
    }
    if matches!(name, "ReadFile" | "WriteFile") {
        if let Some(&count) = a.get(3).filter(|&&count| count != 0) {
            let _ = memory.write_u32_at(count, 0);
        }
    }
    set_error(ctx, ERROR_ACCESS_DENIED);
    Some(ApiOutcome::wide(0, arg_count(name)?))
}
