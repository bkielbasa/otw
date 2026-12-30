//! KERNEL32's `BackupRead`, `BackupSeek` and `BackupWrite` (#2926): a file
//! as a run of streams, each a WIN32_STREAM_ID and its bytes. gVim reads a
//! file it is about to replace with them, to carry its alternate streams
//! over to the new one.
//!
//! As measured on Windows (`scripts/windows-oracle/backup2926.c`, Server
//! 2025 and 2022, x64 and x86 alike, NTFS and FAT32):
//!
//! - A file's bytes are one BACKUP_DATA stream, read from the file's start
//!   wherever its pointer was; an empty file and a folder have none. With
//!   `bProcessSecurity` a BACKUP_SECURITY_DATA stream comes first. A call
//!   goes on from header to bytes and to the next stream until the buffer is
//!   full; at the end it succeeds with 0 bytes.
//! - A header is given before the file is looked at: a handle that may not
//!   read fails with ERROR_ACCESS_DENIED after 20 bytes.
//! - Ending early (`bAbort`) succeeds, writes no count and leaves the
//!   program's context as it was; reading on with it gives 0 bytes.
//! - `BackupSeek` moves within the bytes of one stream: past their end it
//!   moves to it and fails with ERROR_SEEK; in a header, at a stream's end
//!   or without a context it fails, moves 0 and sets no error.
//! - `BackupWrite` writes BACKUP_DATA from the file's start and cuts the
//!   file there. A stream of an unknown kind is ERROR_INVALID_DATA after
//!   its header. On FAT32 an alternate stream is taken and dropped.
//!
//! OTW's files have no alternate streams: none is read, and one written is
//! dropped as on FAT32. A security stream written is dropped too (Windows
//! passes over it without `bProcessSecurity`; with it OTW does not set it).
//! Hard links, extended attributes, reparse points and the other kinds were
//! not measured: they are refused as an unknown one, not dropped unseen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use super::{fail, set_error};
use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_INVALID_DATA: u32 = 13;
const ERROR_SEEK: u32 = 25;

const BACKUP_DATA: u32 = 1;
const BACKUP_SECURITY_DATA: u32 = 3;
const BACKUP_ALTERNATE_DATA: u32 = 4;
/// dwStreamAttributes: the stream is a security descriptor.
const STREAM_CONTAINS_SECURITY: u32 = 2;

const FILE_TYPE_DISK: u32 = 1;
const FILE_BEGIN: u64 = 0;
/// Owner, group and DACL.
const SECURITY: u64 = 7;

/// WIN32_STREAM_ID without its name: kind, attributes, size (64-bit), the
/// name's size.
const HEADER: usize = 20;

/// What the programs' contexts stand for, by the number each one is.
#[derive(Debug, Default)]
pub struct Backups {
    last: u32,
    open: HashMap<u32, Backup>,
}

#[derive(Debug)]
enum Backup {
    Read(Reading),
    Write(Writing),
}

/// A stream still to read: its header's bytes left, then its own.
#[derive(Debug, Clone, Default)]
struct Stream {
    header: Vec<u8>,
    /// The bytes of a stream that is not in the file (the security one's);
    /// None: the file's, `left` of them.
    held: Option<Vec<u8>>,
    left: u64,
}

#[derive(Debug, Clone, Default)]
struct Reading {
    streams: VecDeque<Stream>,
}

#[derive(Debug, Clone, Default)]
struct Writing {
    header: Vec<u8>,
    kind: u32,
    /// The name's bytes still to come, then the stream's.
    name: u64,
    left: u64,
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BackupRead" | "BackupWrite" => 7,
        "BackupSeek" => 6,
        _ => return None,
    })
}

/// One of KERNEL32's functions, its arguments whole; refused for its handle
/// as an import of it is.
fn k32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    if let Some((error, _)) = crate::win32::no_handle::refused(ctx, name, args) {
        set_error(ctx, error);
        return 0;
    }
    let narrow: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
    let import = ImportName::ByName(name.into());
    crate::win32::x64::as_call(ctx, args, || crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, &narrow, 0)).map_or(0, |outcome| outcome.value)
}

/// `f` with `size` bytes of the process's heap.
fn with_scratch<T>(ctx: &ApiContext, size: u32, f: impl FnOnce(u32) -> T) -> Option<T> {
    let at = ctx.shared.borrow_mut().heap.alloc(size)?;
    let value = f(at);
    ctx.shared.borrow_mut().heap.free(at);
    Some(value)
}

fn header(kind: u32, attributes: u32, size: u64) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER);
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes.extend_from_slice(&attributes.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes
}

/// Whether `file` is a file or a folder on a disk; if not, why, as the last
/// error.
fn on_disk(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> bool {
    match k32(ctx, memory, "GetFileType", &[file]) {
        FILE_TYPE_DISK => true,
        // (No handle: GetFileType said so.)
        0 => false,
        _ => {
            set_error(ctx, ERROR_INVALID_FUNCTION);
            false
        }
    }
}

fn move_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, at: u64, from: u64) -> bool {
    k32(ctx, memory, "SetFilePointerEx", &[file, at & 0xFFFF_FFFF, at >> 32, 0, from]) != 0
}

fn file_size(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> Option<u64> {
    with_scratch(ctx, 8, |at| (k32(ctx, memory, "GetFileSizeEx", &[file, at.into()]) != 0).then(|| memory.read_u64_at(at.into()))?)?
}

/// Whether `file` is a folder: its size is no stream's.
fn is_folder(ctx: &ApiContext, file: u64) -> bool {
    ctx.shared.borrow().files.get(&(file as u32)).and_then(|file| file.metadata().ok()).is_some_and(|metadata| metadata.is_dir())
}

/// The file's security descriptor (GetKernelObjectSecurity, which the
/// window stations' part answers).
fn security(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> Option<Vec<u8>> {
    let call = |memory: &mut dyn GuestMemory, at: u32, size: u32, need: u32| {
        let args = [file, SECURITY, at.into(), size.into(), need.into()];
        crate::win32::sandbox::call(ctx, memory, "ADVAPI32.dll", "GetKernelObjectSecurity", &args).map_or(0, |outcome| outcome.value)
    };
    let size = with_scratch(ctx, 4, |need| {
        let _ = memory.write_u32(need, 0);
        call(memory, 0, 0, need);
        memory.read_u32(need)
    })??;
    with_scratch(ctx, size.checked_add(4)?, |at| (call(memory, at, size, at + size) != 0).then(|| memory.read_bytes(at, size as usize))?)?
}

/// The streams of the file, its pointer at its start.
fn streams(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, with_security: bool) -> Option<Reading> {
    if !on_disk(ctx, memory, file) {
        return None;
    }
    let mut streams = VecDeque::new();
    if with_security {
        let bytes = security(ctx, memory, file)?;
        streams.push_back(Stream { header: header(BACKUP_SECURITY_DATA, STREAM_CONTAINS_SECURITY, bytes.len() as u64), left: bytes.len() as u64, held: Some(bytes) });
    }
    let size = if is_folder(ctx, file) { 0 } else { file_size(ctx, memory, file).unwrap_or(0) };
    if size != 0 {
        move_to(ctx, memory, file, 0, FILE_BEGIN);
        streams.push_back(Stream { header: header(BACKUP_DATA, 0, size), held: None, left: size });
    }
    Some(Reading { streams })
}

/// ReadFile or WriteFile of up to `size` bytes at `at`: how many it moved.
fn moved(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, file: u64, at: u64, size: u64) -> Option<u64> {
    let size = size.min(0x7FFF_FFFF);
    with_scratch(ctx, 4, |count| {
        let _ = memory.write_u32(count, 0);
        let done = k32(ctx, memory, name, &[file, at, size, count.into(), 0]) != 0;
        done.then(|| memory.read_u32(count).unwrap_or(0).into())
    })?
}

/// Fills `size` bytes at `at`: how many it could, and whether nothing
/// failed.
fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, reading: &mut Reading, file: u64, at: u64, size: u64) -> (u64, bool) {
    let mut done = 0;
    while done < size {
        let Some(stream) = reading.streams.front_mut() else { break };
        let room = size - done;
        if !stream.header.is_empty() {
            let part: Vec<u8> = stream.header.drain(..room.min(stream.header.len() as u64) as usize).collect();
            let _ = memory.write_bytes_at(at + done, &part);
            done += part.len() as u64;
        } else if stream.left == 0 {
            reading.streams.pop_front();
        } else if let Some(held) = &mut stream.held {
            let part: Vec<u8> = held.drain(..room.min(stream.left) as usize).collect();
            let _ = memory.write_bytes_at(at + done, &part);
            stream.left -= part.len() as u64;
            done += part.len() as u64;
        } else {
            match moved(ctx, memory, "ReadFile", file, at + done, room.min(stream.left)) {
                None => return (done, false),
                // (The file was cut meanwhile: nothing more to give.)
                Some(0) => stream.left = 0,
                Some(n) => {
                    stream.left -= n;
                    done += n;
                }
            }
        }
    }
    (done, true)
}

/// Takes `size` bytes at `at`: how many it could, and whether nothing
/// failed.
fn write(ctx: &ApiContext, memory: &mut dyn GuestMemory, writing: &mut Writing, file: u64, at: u64, size: u64) -> (u64, bool) {
    let mut done = 0;
    loop {
        let room = size - done;
        if writing.header.len() < HEADER {
            let part = room.min((HEADER - writing.header.len()) as u64);
            if part == 0 {
                return (done, true);
            }
            let Some(bytes) = memory.read_bytes_at(at + done, part as usize) else { return (done, false) };
            writing.header.extend_from_slice(&bytes);
            done += part;
            if writing.header.len() < HEADER {
                return (done, true);
            }
            let word = |i: usize| u32::from_le_bytes([writing.header[i], writing.header[i + 1], writing.header[i + 2], writing.header[i + 3]]);
            let (kind, left, name) = (word(0), u64::from(word(12)) << 32 | u64::from(word(8)), word(16));
            (writing.kind, writing.left, writing.name) = (kind, left, name.into());
            match kind {
                BACKUP_DATA => {
                    if !on_disk(ctx, memory, file) || !move_to(ctx, memory, file, 0, FILE_BEGIN) {
                        return (done, false);
                    }
                }
                BACKUP_SECURITY_DATA | BACKUP_ALTERNATE_DATA => {}
                _ => {
                    set_error(ctx, ERROR_INVALID_DATA);
                    return (done, false);
                }
            }
        } else if writing.name != 0 {
            let part = room.min(writing.name);
            if part == 0 {
                return (done, true);
            }
            writing.name -= part;
            done += part;
        } else if writing.left != 0 {
            let mut part = room.min(writing.left);
            if part == 0 {
                return (done, true);
            }
            if writing.kind == BACKUP_DATA {
                match moved(ctx, memory, "WriteFile", file, at + done, part) {
                    Some(n) if n != 0 => part = n,
                    _ => return (done, false),
                }
            }
            writing.left -= part;
            done += part;
        } else {
            // The stream's end: the file is no longer than it.
            if writing.kind == BACKUP_DATA && k32(ctx, memory, "SetEndOfFile", &[file]) == 0 {
                return (done, false);
            }
            *writing = Writing::default();
        }
    }
}

/// The context's number at `at` and what it stands for, taken out of the
/// process's.
fn take(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64) -> (u64, Option<Backup>) {
    let id = memory.read_ptr_at(at).unwrap_or(0);
    let backup = u32::try_from(id).ok().and_then(|id| ctx.shared.borrow_mut().ext.get_mut::<Backups>().open.remove(&id));
    (id, backup)
}

/// `backup` as the context at `at`: under `id`, or a number of its own.
fn keep(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, id: u64, backup: Backup) {
    let mut shared = ctx.shared.borrow_mut();
    let backups = shared.ext.get_mut::<Backups>();
    let id = match id as u32 {
        0 => {
            backups.last += 1;
            backups.last * 0x10
        }
        id => id,
    };
    backups.open.insert(id, backup);
    drop(shared);
    let _ = memory.write_ptr_at(at, id.into());
}

/// (file, bytes to skip: low, high, &moved low, &moved high, &context).
fn seek(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let by = (a[2] & 0xFFFF_FFFF) << 32 | (a[1] & 0xFFFF_FFFF);
    let (id, backup) = take(ctx, memory, a[5]);
    let (mut gone, mut answer) = (0, 0);
    if let Some(mut backup) = backup {
        if let Backup::Read(Reading { streams }) = &mut backup {
            if let Some(stream) = streams.front_mut().filter(|stream| stream.header.is_empty() && stream.left != 0) {
                let part = by.min(stream.left);
                let there = match &mut stream.held {
                    Some(held) => {
                        held.drain(..part as usize);
                        true
                    }
                    None => move_to(ctx, memory, a[0], part, 1),
                };
                if there {
                    stream.left -= part;
                    gone = part;
                    answer = if part == by { 1 } else { fail(ctx, ERROR_SEEK) };
                }
            }
        }
        keep(ctx, memory, a[5], id, backup);
    }
    let _ = memory.write_u32_at(a[3], gone as u32);
    let _ = memory.write_u32_at(a[4], (gone >> 32) as u32);
    answer
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    if a.len() < arg_count(name)? {
        return None;
    }
    if name == "BackupSeek" {
        return Some(seek(ctx, memory, a));
    }
    // (file, buffer, its size, &count, end early, security too, &context)
    let (file, at, size, count, context) = (a[0], a[1], a[2] & 0xFFFF_FFFF, a[3], a[6]);
    let (id, backup) = take(ctx, memory, context);
    if a[4] as u32 != 0 {
        return Some(1);
    }
    let _ = memory.write_u32_at(count, 0);
    let (backup, done, fine) = if name == "BackupRead" {
        let mut reading = match backup {
            Some(Backup::Read(reading)) => reading,
            // (An ended one's number: nothing more.)
            _ if id != 0 => Reading::default(),
            _ => match streams(ctx, memory, file, a[5] as u32 != 0) {
                Some(reading) => reading,
                None => return Some(0),
            },
        };
        let (done, fine) = read(ctx, memory, &mut reading, file, at, size);
        (Backup::Read(reading), done, fine)
    } else {
        let mut writing = match backup {
            Some(Backup::Write(writing)) => writing,
            _ => Writing::default(),
        };
        let (done, fine) = write(ctx, memory, &mut writing, file, at, size);
        (Backup::Write(writing), done, fine)
    };
    keep(ctx, memory, context, id, backup);
    let _ = memory.write_u32_at(count, done as u32);
    Some(fine.into())
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
