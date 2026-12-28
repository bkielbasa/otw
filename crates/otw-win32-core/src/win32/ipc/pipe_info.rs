//! What a pipe end says of itself as a file (#1869) and of the processes
//! at its ends (#1853), as Windows answers (`api1884.c` rounds `pipe-*`
//! and `npid-*`, Server 2025 and 2022, x64 and x86 alike):
//!
//! - GetFileInformationByHandleEx of either end of a named or an
//!   anonymous pipe: FileBasicInfo no times and FILE_ATTRIBUTE_NORMAL;
//!   FileStandardInfo an allocation of both its buffers together, no end
//!   of file, one link and a delete pending; FileNameInfo the name as its
//!   server made it, from the backslash after `\\.\pipe` (an anonymous
//!   pipe's is empty), ERROR_MORE_DATA with the length when it does not
//!   fit; every other class ERROR_INVALID_PARAMETER. Crashpad's handler
//!   learns the name of the pipe its client handed it so (and ended at
//!   once when OTW said ERROR_INVALID_HANDLE).
//! - GetFileInformationByHandle: FILE_ATTRIBUTE_NORMAL, no times, no
//!   volume, no size, one link, an index the pipe's.
//! - GetNamedPipeClientProcessId / ServerProcessId (and the SessionId
//!   pair) of either end: the process that opened the client end (until a
//!   DisconnectNamedPipe; ERROR_NOT_FOUND while there is none) and the one
//!   that made the server end; an anonymous pipe's both its maker. A NULL
//!   out pointer ERROR_INSUFFICIENT_BUFFER, a handle that is no pipe end
//!   the pipe control calls' error (`not_pipe`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_NOT_FOUND: u32 = 1168;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetFileInformationByHandleEx" => 4,
        "GetFileSize" | "GetFileSizeEx" => 2,
        "GetFileInformationByHandle" | "GetNamedPipeClientProcessId" | "GetNamedPipeServerProcessId" | "GetNamedPipeClientSessionId"
        | "GetNamedPipeServerSessionId" => 2,
        _ => return None,
    })
}

/// The name FileNameInfo gives for a pipe CreateNamedPipe was given
/// `raw` (`\\.\pipe\Otw.Mixed\Case`: `\Otw.Mixed\Case`, its case kept).
pub(super) fn shown_name(raw: &str) -> String {
    let prefix = "\\\\.\\pipe".len();
    match raw.get(..prefix) {
        Some(head) if head.eq_ignore_ascii_case("\\\\.\\pipe") || head.eq_ignore_ascii_case("\\\\?\\pipe") => raw[prefix..].to_string(),
        _ => String::new(),
    }
}

/// The pipe's name as FileNameInfo gives it, its buffers' sizes, its ends'
/// processes, the bytes waiting for each side.
fn facts(pipe: u64) -> (String, [u32; 2], [u32; 2], [usize; 2]) {
    kobj::with(|k| k.pipes.get(&pipe).map(|p| (p.shown.clone(), p.sizes, p.pids, [p.inbound[0].len(), p.inbound[1].len()]))).unwrap_or_default()
}

/// The size of each information class's structure a pipe answers.
fn least(class: u32) -> usize {
    match class {
        0 => 40,
        1 => 24,
        // FILE_NAME_INFO: the length and one character, padded.
        2 => 8,
        // FILE_ALIGNMENT_INFO.
        _ => 4,
    }
}

/// One of the calls, if `name` is one of them: the file calls only for a
/// pipe end (None for anything else: the files' own code answers), the
/// pipe process calls for every handle.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(0, count))
    };
    let end = pipe_end(ctx, p(0));
    match name {
        "GetFileInformationByHandleEx" => {
            let (pipe, side) = end?;
            let (shown, sizes, _, waiting) = facts(pipe);
            // The buffer whole: a 64-bit program's may be above 4 GiB.
            let (buffer, size) = (a.get(2).copied().unwrap_or(0), p(3));
            let mut bytes = Vec::new();
            // FileStorageInfo ERROR_NOT_SUPPORTED; a buffer smaller than
            // the class's structure ERROR_BAD_LENGTH (`r2-pipe`).
            if p(1) == 16 {
                return fail(ERROR_NOT_SUPPORTED);
            }
            if matches!(p(1), 0 | 1 | 2 | 17) && (size as usize) < least(p(1)) {
                return fail(ERROR_BAD_LENGTH);
            }
            match p(1) {
                // FileBasicInfo: four times, the attributes, padding.
                0 => {
                    bytes.extend_from_slice(&[0; 32]);
                    bytes.extend_from_slice(&FILE_ATTRIBUTE_NORMAL.to_le_bytes());
                    bytes.extend_from_slice(&[0; 4]);
                }
                // FileStandardInfo: allocation, end of file, links, delete
                // pending, directory, padding.
                1 => {
                    // The end of file: the bytes waiting for this end (after
                    // 5 written by the client the server's 5, the client's 0).
                    bytes.extend_from_slice(&(u64::from(sizes[0]) + u64::from(sizes[1])).to_le_bytes());
                    bytes.extend_from_slice(&(waiting[usize::from(side & 1)] as u64).to_le_bytes());
                    bytes.extend_from_slice(&1u32.to_le_bytes());
                    bytes.extend_from_slice(&[1, 0, 0, 0]);
                }
                // FileNameInfo: the length in bytes, then as much of the
                // name as fits (12 bytes: `\otw`, and ERROR_MORE_DATA).
                2 => {
                    let units: Vec<u8> = shown.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    let _ = memory.write_u32_at(buffer, units.len() as u32);
                    let room = (size as usize - 4).min(units.len());
                    let _ = memory.write_bytes_at(buffer + 4, &units[..room]);
                    if room < units.len() {
                        return fail(ERROR_MORE_DATA);
                    }
                    return ok(1);
                }
                // FileAlignmentInfo: succeeds (the value was not printed;
                // a pipe needs no alignment: 0, FILE_BYTE_ALIGNMENT).
                17 => bytes.extend_from_slice(&0u32.to_le_bytes()),
                _ => return fail(ERROR_INVALID_PARAMETER),
            }
            let _ = memory.write_bytes_at(buffer, &bytes);
            ok(1)
        }
        // (file, &high) and (file, &size): 0 of an end with nothing to
        // read, the last error left alone (`hang2300.c`, #2350). With
        // bytes waiting it was not measured: FileStandardInfo's end of
        // file, which is where Windows takes a file's size from.
        "GetFileSize" | "GetFileSizeEx" => {
            let (pipe, side) = end?;
            let size = facts(pipe).3[usize::from(side & 1)] as u64;
            let at = a.get(1).copied().unwrap_or(0);
            if name == "GetFileSizeEx" {
                let _ = memory.write_bytes_at(at, &size.to_le_bytes());
                return ok(1);
            }
            if at != 0 {
                let _ = memory.write_u32_at(at, (size >> 32) as u32);
            }
            ok(size & 0xFFFF_FFFF)
        }
        // (file, &BY_HANDLE_FILE_INFORMATION)
        "GetFileInformationByHandle" => {
            let (pipe, _) = end?;
            let mut bytes = Vec::with_capacity(52);
            bytes.extend_from_slice(&FILE_ATTRIBUTE_NORMAL.to_le_bytes());
            // Three times, the volume, the size (high, low).
            bytes.extend_from_slice(&[0; 36]);
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&(pipe as u32).to_le_bytes());
            let _ = memory.write_bytes_at(a.get(1).copied().unwrap_or(0), &bytes);
            ok(1)
        }
        _ => {
            let Some((pipe, _)) = end else {
                // A mailslot's handle ERROR_INVALID_PARAMETER, a file's
                // ERROR_INVALID_FUNCTION (`r2-ms cpid`, `r2-file cpid`).
                let me = pid(ctx);
                if kobj::with(|k| matches!(k.get(me, p(0)), Some(Object::Mailslot { .. } | Object::MailslotFile { .. }))) {
                    return fail(ERROR_INVALID_PARAMETER);
                }
                return fail(not_pipe::error_of(ctx, p(0), not_pipe::Ask::Control));
            };
            if p(1) == 0 {
                return fail(ERROR_INSUFFICIENT_BUFFER);
            }
            let (_, _, pids, _) = facts(pipe);
            let client = name.starts_with("GetNamedPipeClient");
            let process = if client { pids[1] } else { pids[0] };
            if process == 0 {
                return fail(ERROR_NOT_FOUND);
            }
            let value = if name.ends_with("SessionId") { kobj::SESSION } else { process };
            let _ = memory.write_u32_at(a.get(1).copied().unwrap_or(0), value);
            ok(1)
        }
    }
}

#[cfg(test)]
#[path = "pipe_info_tests.rs"]
pub(super) mod tests;
