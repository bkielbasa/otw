//! What NTDLL's and KERNEL32's information calls answer for a socket (a
//! socket or a copy, `registry::handle_call`, #1596), as
//! `ntfile1599.c sock1596` saw them on Windows Server 2025 and 2022,
//! 32-bit and 64-bit alike, the same for a TCP socket unconnected, a
//! listener, a connection's two ends and a UDP socket:
//!
//! - The I/O manager's checks come first, as for a file: the class
//!   (STATUS_INVALID_INFO_CLASS; a 32-bit process's query
//!   STATUS_NOT_IMPLEMENTED), the length (STATUS_INFO_LENGTH_MISMATCH),
//!   the buffer (STATUS_ACCESS_VIOLATION).
//! - NtQueryInformationFile answers what the I/O manager keeps of the
//!   handle: its access (0x16019F, no DELETE), its mode (0, or
//!   FILE_SYNCHRONOUS_IO_NONALERT for a socket made without overlapped
//!   I/O, and the bits set), alignment 0, I/O priority 2 (and what it is
//!   set to), no process ids, not remote, the completion notification
//!   modes, and of a socket without overlapped I/O the position it was
//!   set to; every other class is AFD's, which has none of them:
//!   STATUS_NOT_IMPLEMENTED, the IO_STATUS_BLOCK left.
//! - NtQueryVolumeInformationFile: the device (FILE_DEVICE_NAMED_PIPE,
//!   0x20000); the driver path class STATUS_INVALID_PARAMETER; the rest
//!   STATUS_NOT_IMPLEMENTED, the IO_STATUS_BLOCK zeroed for a socket with
//!   overlapped I/O and left for one without; NtFlushBuffersFile
//!   STATUS_NOT_IMPLEMENTED, the IO_STATUS_BLOCK the same.
//! - NtSetInformationFile: the disposition and renames need DELETE
//!   (STATUS_ACCESS_DENIED); the mode as a file's (`ntfile::query`'s rule:
//!   the synchronous bit is the socket's own); the position of a socket
//!   without overlapped I/O; the completion port (once, of a socket with
//!   overlapped I/O); the notification modes (added, of one with
//!   overlapped I/O); the I/O priority; the rest STATUS_NOT_IMPLEMENTED.
//!   A refusal leaves the IO_STATUS_BLOCK, a success zeroes it.
//! - KERNEL32: GetFileInformationByHandle fails with ERROR_INVALID_FUNCTION;
//!   GetFileInformationByHandleEx answers FileAlignmentInfo (0), fails
//!   the classes it has no query of with ERROR_INVALID_PARAMETER and the
//!   others with ERROR_INVALID_FUNCTION; SetFileInformationByHandle is
//!   NtSetInformationFile's (FileIoPriorityHintInfo taken, the basic
//!   class, the allocation and the end of file ERROR_INVALID_FUNCTION,
//!   the disposition and the rename ERROR_ACCESS_DENIED), a size too
//!   small ERROR_BAD_LENGTH.
//!
//! A socket's copy (DuplicateHandle) is the same file object: its mode,
//! position and notification modes are the socket's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::ntfile::query::{
    write_io_status_at, writable_at, STATUS_ACCESS_DENIED, STATUS_ACCESS_VIOLATION, STATUS_DATATYPE_MISALIGNMENT, STATUS_INFO_LENGTH_MISMATCH, STATUS_INVALID_INFO_CLASS,
    STATUS_INVALID_PARAMETER, STATUS_NOT_IMPLEMENTED,
};

/// What NtQueryInformationFile's FileAccessInformation says of every
/// socket: SYNCHRONIZE, WRITE_DAC, READ_CONTROL and FILE_GENERIC_READ and
/// _WRITE's file rights.
const SOCKET_ACCESS: u32 = 0x0016_019F;
const FILE_DEVICE_NAMED_PIPE: u32 = 0x11;
const FILE_DEVICE_ALLOW_APPCONTAINER_TRAVERSAL: u32 = 0x2_0000;
/// FILE_SYNCHRONOUS_IO_ALERT and _NONALERT.
const SYNCHRONOUS: u32 = 0x10 | 0x20;
/// FILE_WRITE_THROUGH, FILE_SEQUENTIAL_ONLY: the mode bits one may set.
const SETTABLE: u32 = 0x2 | 0x4;
/// IoPriorityNormal.
const NORMAL_PRIORITY: u32 = 2;

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// What the I/O manager keeps of each socket's file object: the mode
/// bits set, the position (of a socket without overlapped I/O) and the
/// I/O priority set, by the socket WinSock keeps it by.
#[derive(Default)]
pub(super) struct Files {
    modes: HashMap<u32, u32>,
    positions: HashMap<u32, u64>,
    priorities: HashMap<u32, u32>,
}

/// `socket` is closed: what was kept of it goes.
pub(super) fn closed(ctx: &ApiContext, socket: u32) {
    if let Some(files) = ctx.shared.borrow_mut().ext.find_mut::<Files>() {
        files.modes.remove(&socket);
        files.positions.remove(&socket);
        files.priorities.remove(&socket);
    }
}

/// A socket's handle (or a copy's), as a call names it.
struct Socket {
    handle: u32,
    socket: u32,
    /// Made without overlapped I/O.
    synchronous: bool,
}

impl Socket {
    fn of(ctx: &ApiContext, handle: u32) -> Option<Self> {
        let socket = file_handle::socket_of(ctx, handle);
        let synchronous = ctx.shared.borrow().ext.find::<WinSockState>()?.sockets.get(&socket)?.synchronous;
        Some(Self { handle, socket, synchronous })
    }

    fn mode(&self, ctx: &ApiContext) -> u32 {
        let set = ctx.shared.borrow().ext.find::<Files>().and_then(|files| files.modes.get(&self.socket).copied()).unwrap_or(0);
        set | if self.synchronous { 0x20 } else { 0 }
    }

    fn position(&self, ctx: &ApiContext) -> u64 {
        ctx.shared.borrow().ext.find::<Files>().and_then(|files| files.positions.get(&self.socket).copied()).unwrap_or(0)
    }

    fn priority(&self, ctx: &ApiContext) -> u32 {
        ctx.shared.borrow().ext.find::<Files>().and_then(|files| files.priorities.get(&self.socket).copied()).unwrap_or(NORMAL_PRIORITY)
    }
}

/// The calls of a socket answered here; `None`: another handle or call.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let socket = Socket::of(ctx, u32::try_from(arg(0)).ok()?)?;
    let status = |status: u32, count: usize| Some(ApiOutcome::wide(u64::from(status), count));
    match name {
        "NtQueryInformationFile" => status(query(ctx, memory, &socket, args), 5),
        "NtQueryVolumeInformationFile" => status(volume(memory, &socket, args), 5),
        "NtFlushBuffersFile" => {
            let size = 2 * memory.ptr_size() as usize;
            if !writable_at(memory, arg(1), size) {
                return status(STATUS_ACCESS_VIOLATION, 2);
            }
            // (Zeroed for a socket with overlapped I/O, left without.)
            if !socket.synchronous {
                write_io_status_at(memory, arg(1), 0, 0);
            }
            status(STATUS_NOT_IMPLEMENTED, 2)
        }
        "NtSetInformationFile" => {
            let ptr = memory.ptr_size();
            // (The IO_STATUS_BLOCK and the information whole, #2084.)
            let (status_at, info, length, class) = (arg(1), arg(2), arg(3) as u32 as usize, arg(4) as u32);
            let Some(fixed) = set_fixed_length(class, ptr) else {
                return status(STATUS_INVALID_INFO_CLASS, 5);
            };
            if length < fixed {
                return status(STATUS_INFO_LENGTH_MISMATCH, 5);
            }
            let done = set(ctx, memory, &socket, info, class);
            if done == 0 && status_at != 0 {
                write_io_status_at(memory, status_at, 0, 0);
            }
            status(done, 5)
        }
        "GetFileInformationByHandle" => {
            ctx.shared.borrow_mut().last_error = ERROR_INVALID_FUNCTION;
            Some(ApiOutcome::wide(0, 2))
        }
        "GetFileInformationByHandleEx" => Some(ApiOutcome::wide(u64::from(information_ex(ctx, memory, arg(1) as u32, arg(2), arg(3) as u32)), 4)),
        "SetFileInformationByHandle" => {
            let done = set_by_handle(ctx, memory, &socket, arg(1) as u32, arg(2), arg(3) as u32)?;
            Some(ApiOutcome::wide(u64::from(done), 4))
        }
        _ => None,
    }
}

/// The fixed part of a class NtSetInformationFile sets (`ntfile::set`'s,
/// and FileIoPriorityHintInformation's).
fn set_fixed_length(class: u32, ptr: u32) -> Option<usize> {
    match class {
        43 => Some(4),
        _ => crate::win32::ntfile::set::fixed_length(class, ptr),
    }
}

/// NtQueryInformationFile(socket, &io status, buffer, length, class).
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: &Socket, a: &[u64]) -> u32 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0);
    let (status_at, buffer, length, class) = (p(1), p(2), p(3) as u32 as usize, p(4) as u32);
    let ptr = memory.ptr_size();
    let Some(fixed) = crate::win32::ntfile::query::fixed_length(class, ptr) else {
        return if ptr == 4 { STATUS_NOT_IMPLEMENTED } else { STATUS_INVALID_INFO_CLASS };
    };
    if length < fixed {
        return STATUS_INFO_LENGTH_MISMATCH;
    }
    if ptr == 8 && class != 51 && buffer % 4 != 0 {
        return STATUS_DATATYPE_MISALIGNMENT;
    }
    if !writable_at(memory, buffer, length) || !writable_at(memory, status_at, 2 * ptr as usize) {
        return STATUS_ACCESS_VIOLATION;
    }
    let bytes = match class {
        8 => SOCKET_ACCESS.to_le_bytes().to_vec(),
        14 if socket.synchronous => socket.position(ctx).to_le_bytes().to_vec(),
        16 => socket.mode(ctx).to_le_bytes().to_vec(),
        17 => vec![0; 4],
        41 => crate::win32::kernel32::handle_notification_modes(ctx, socket.handle).to_le_bytes().to_vec(),
        43 => socket.priority(ctx).to_le_bytes().to_vec(),
        // No process listed: the count and its ULONG_PTR's room, 8 bytes
        // in a 32-bit process too.
        47 => vec![0; 8],
        51 => vec![0],
        _ => return STATUS_NOT_IMPLEMENTED,
    };
    if memory.write_bytes_at(buffer, &bytes).is_none() {
        return STATUS_ACCESS_VIOLATION;
    }
    write_io_status_at(memory, status_at, 0, bytes.len() as u64);
    0
}

/// NtQueryVolumeInformationFile(socket, &io status, buffer, length, class).
fn volume(memory: &mut dyn GuestMemory, socket: &Socket, a: &[u64]) -> u32 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0);
    let (status_at, buffer, length, class) = (p(1), p(2), p(3) as u32 as usize, p(4) as u32);
    let Some(fixed) = crate::win32::ntfile::volume::fixed_length(class) else {
        return STATUS_INVALID_INFO_CLASS;
    };
    if length < fixed {
        return STATUS_INFO_LENGTH_MISMATCH;
    }
    let size = 2 * memory.ptr_size() as usize;
    if !writable_at(memory, buffer, length) || !writable_at(memory, status_at, size) {
        return STATUS_ACCESS_VIOLATION;
    }
    match class {
        // (FileFsDriverPathInformation: any device's.)
        9 => STATUS_INVALID_PARAMETER,
        4 => {
            let bytes: Vec<u8> = [FILE_DEVICE_NAMED_PIPE, FILE_DEVICE_ALLOW_APPCONTAINER_TRAVERSAL].iter().flat_map(|v| v.to_le_bytes()).collect();
            if memory.write_bytes_at(buffer, &bytes).is_none() {
                return STATUS_ACCESS_VIOLATION;
            }
            write_io_status_at(memory, status_at, 0, 8);
            0
        }
        _ => {
            if !socket.synchronous {
                write_io_status_at(memory, status_at, 0, 0);
            }
            STATUS_NOT_IMPLEMENTED
        }
    }
}

/// NtSetInformationFile of `class` from `info` (its length checked): the
/// status.
fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: &Socket, info: u64, class: u32) -> u32 {
    let ptr = u64::from(memory.ptr_size());
    match class {
        // Disposition(Ex), rename(Ex): the handle has no DELETE.
        10 | 13 | 64 | 65 => STATUS_ACCESS_DENIED,
        14 if socket.synchronous => {
            let offset = memory.read_u64_at(info).unwrap_or(0);
            if (offset as i64) < 0 {
                return STATUS_INVALID_PARAMETER;
            }
            ctx.shared.borrow_mut().ext.get_mut::<Files>().positions.insert(socket.socket, offset);
            0
        }
        16 => {
            let mode = memory.read_u32_at(info).unwrap_or(0);
            let asked = mode & SYNCHRONOUS;
            if mode & !(SETTABLE | SYNCHRONOUS) != 0 || asked == SYNCHRONOUS || (asked != 0) != socket.synchronous {
                return STATUS_INVALID_PARAMETER;
            }
            ctx.shared.borrow_mut().ext.get_mut::<Files>().modes.insert(socket.socket, mode & SETTABLE);
            0
        }
        // (Port, Key): CreateIoCompletionPort's, once; a socket without
        // overlapped I/O has none.
        30 => {
            let port = memory.read_ptr_at(info).unwrap_or(0) as u32;
            let key = memory.read_ptr_at(info + ptr).unwrap_or(0) as u32;
            if socket.synchronous || port == 0 {
                return STATUS_INVALID_PARAMETER;
            }
            let args = [u64::from(socket.handle), u64::from(port), u64::from(key), 0];
            let bound = crate::win32::nt::call(ctx, memory, "CreateIoCompletionPort", &args).is_some_and(|outcome| outcome.value != 0);
            if bound { 0 } else { STATUS_INVALID_PARAMETER }
        }
        // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS and
        // FILE_SKIP_SET_EVENT_ON_HANDLE, added (the other bits taken and
        // not kept).
        41 if socket.synchronous => STATUS_INVALID_PARAMETER,
        41 => {
            let modes = memory.read_u32_at(info).unwrap_or(0) & 0x3;
            match crate::win32::kernel32::set_handle_notification_modes(ctx, socket.handle, modes) {
                Ok(()) => 0,
                Err(_) => STATUS_INVALID_PARAMETER,
            }
        }
        // FILE_IO_PRIORITY_HINT_INFORMATION: IoPriorityVeryLow to
        // IoPriorityCritical.
        43 => {
            let priority = memory.read_u32_at(info).unwrap_or(0);
            if priority > 4 {
                return STATUS_INVALID_PARAMETER;
            }
            ctx.shared.borrow_mut().ext.get_mut::<Files>().priorities.insert(socket.socket, priority);
            0
        }
        _ => STATUS_NOT_IMPLEMENTED,
    }
}

/// GetFileInformationByHandleEx(socket, class, buffer, size): 1, or 0
/// and the last error.
fn information_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: u32, buffer: u64, size: u32) -> u32 {
    let error = match class {
        // FileAlignmentInfo: FILE_BYTE_ALIGNMENT.
        17 if size < 4 => ERROR_BAD_LENGTH,
        17 => match memory.write_u32_at(buffer, 0) {
            Some(()) => return 1,
            None => 998, // ERROR_NOACCESS
        },
        // The classes there is no query of: FileRenameInfo,
        // FileDispositionInfo, FileAllocationInfo, FileEndOfFileInfo,
        // FileIoPriorityHintInfo, FileDispositionInfoEx, FileRenameInfoEx
        // (set only), and those past the last.
        3..=6 | 12 | 21 | 22 => ERROR_INVALID_PARAMETER,
        0..=24 => ERROR_INVALID_FUNCTION,
        _ => ERROR_INVALID_PARAMETER,
    };
    ctx.shared.borrow_mut().last_error = error;
    0
}

/// SetFileInformationByHandle(socket, class, buffer, size) of the classes
/// measured: 1, or 0 and the last error; `None` for another class.
fn set_by_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, socket: &Socket, class: u32, buffer: u64, size: u32) -> Option<u32> {
    // FileBasicInfo, FileRenameInfo, FileDispositionInfo,
    // FileAllocationInfo, FileEndOfFileInfo, FileIoPriorityHintInfo,
    // FileDispositionInfoEx: their sizes.
    let fixed = match class {
        0 => 40,
        3 => 2 * memory.ptr_size() + 4 + 2,
        4 => 1,
        5 | 6 => 8,
        12 | 21 => 4,
        _ => return None,
    };
    let error = if size < fixed {
        ERROR_BAD_LENGTH
    } else {
        match class {
            3 | 4 | 21 => ERROR_ACCESS_DENIED,
            12 => match memory.read_u32_at(buffer).unwrap_or(u32::MAX) {
                // (IoPriorityVeryLow to IoPriorityCritical.)
                priority @ 0..=4 => {
                    ctx.shared.borrow_mut().ext.get_mut::<Files>().priorities.insert(socket.socket, priority);
                    return Some(1);
                }
                _ => ERROR_INVALID_PARAMETER,
            },
            _ => ERROR_INVALID_FUNCTION,
        }
    };
    ctx.shared.borrow_mut().last_error = error;
    Some(0)
}

#[cfg(test)]
#[path = "file_info_tests.rs"]
mod tests;
