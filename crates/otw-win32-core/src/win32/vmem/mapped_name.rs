//! The name of the file mapped at an address (#1410):
//! NtQueryVirtualMemory's MemoryMappedFilenameInformation and
//! GetMappedFileName (K32GetMappedFileName), as Windows answers them
//! (`scripts/windows-oracle/view1409.c`, its `mapped1410` round).
//!
//! An address anywhere in a view of a file (any offset) or in a loaded
//! image (its headers, code, data, its last byte; the program, kernel32,
//! ntdll) is named by the file's NT path (`\Device\HarddiskVolume1\...`,
//! the device QueryDosDevice gives the drive: `crt::volume_device`); a
//! view of the paging file (named or not) is STATUS_FILE_INVALID; private
//! memory, the heap, the stack, a free address and 0 STATUS_INVALID_ADDRESS;
//! an address past the program's space STATUS_INVALID_PARAMETER. Another
//! process answers for itself (`remote::Request::MappedName`) through a
//! handle with PROCESS_QUERY_LIMITED_INFORMATION (else
//! STATUS_ACCESS_DENIED); an ended one STATUS_PROCESS_IS_TERMINATING; a
//! handle that is no process's STATUS_INVALID_HANDLE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::sync::access;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

use super::views::{STATUS_FILE_INVALID, STATUS_INVALID_ADDRESS};

pub const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
pub const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
pub const STATUS_PROCESS_IS_TERMINATING: u32 = 0xC000_010A;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const STATUS_BUFFER_OVERFLOW: u32 = 0x8000_0005;
const STATUS_OBJECT_PATH_INVALID: u32 = 0xC000_0039;

/// The highest address a 64-bit program's own memory reaches
/// (MmHighestUserAddress).
const HIGHEST_64: u64 = 0x7FFF_FFFE_FFFF;
/// ... and a 32-bit one's, at most (a large-address-aware program's).
const HIGHEST_32: u64 = 0xFFFE_FFFF;

/// The name of what is mapped at `address` in this process, or the status.
pub fn here(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u64) -> Result<String, u32> {
    let highest = if memory.ptr_size() == 8 { HIGHEST_64 } else { HIGHEST_32 };
    if address > highest {
        return Err(STATUS_INVALID_PARAMETER);
    }
    if address >> 32 == 0 {
        match super::views::file_name(ctx, address as u32) {
            Err(STATUS_INVALID_ADDRESS) => {}
            answer => return answer,
        }
    }
    // (Either address of a program mapped twice, #1470.)
    let Some(image) = super::images::image_at(ctx, memory, address) else {
        return Err(STATUS_INVALID_ADDRESS);
    };
    let path = crate::win32::kernel32::module_path(ctx, image.base);
    Ok(crate::win32::procs::api::device_path(&String::from_utf8_lossy(&path)))
}

/// The name of what is mapped at `address` in the process `process` (a
/// handle; the pseudo-handle this one), or the status.
pub fn of_process(ctx: &ApiContext, memory: &mut dyn GuestMemory, process: u64, address: u64) -> Result<String, u32> {
    let handle = process as u32;
    let me = ctx.shared.borrow().pid;
    let pid = if handle == u32::MAX { Some(me) } else if access::kind_of(ctx, handle) == Some(access::Kind::Process) { crate::win32::sync::process_id(ctx, handle) } else { None };
    let Some(pid) = pid else {
        return Err(STATUS_INVALID_HANDLE);
    };
    if handle != u32::MAX && access::denies(ctx, handle, access::PROCESS_QUERY_LIMITED_INFORMATION) {
        return Err(access::STATUS_ACCESS_DENIED);
    }
    if pid == me {
        return here(ctx, memory, address);
    }
    use crate::win32::remote::{ask, can_ask, Reply, Request};
    // (Ended, or ending as it was asked: its request failed with
    // ERROR_PARTIAL_COPY, `remote::close`. One created suspended that has
    // not come to wait for its resume yet is asked all the same, as
    // ReadProcessMemory asks it, #1533.)
    if !can_ask(pid) {
        return Err(STATUS_PROCESS_IS_TERMINATING);
    }
    match ask(ctx, memory, pid, Request::MappedName { address }) {
        Some(Reply::Bytes(bytes)) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Some(Reply::Failed(status)) if status >> 30 != 0 => Err(status),
        Some(Reply::Value(_) | Reply::Registers(_)) => Err(STATUS_INVALID_ADDRESS),
        Some(Reply::Failed(_)) | None => Err(STATUS_PROCESS_IS_TERMINATING),
    }
}

/// What GetMappedFileName's last error is for a status.
pub fn win32_error(status: u32) -> u32 {
    match status {
        STATUS_FILE_INVALID => 1006,                                 // ERROR_FILE_INVALID
        STATUS_INVALID_PARAMETER => 87,                              // ERROR_INVALID_PARAMETER
        STATUS_INVALID_HANDLE => 6,                                  // ERROR_INVALID_HANDLE
        access::STATUS_ACCESS_DENIED | STATUS_PROCESS_IS_TERMINATING => 5, // ERROR_ACCESS_DENIED
        _ => 59,                                                     // ERROR_UNEXP_NET_ERR (STATUS_INVALID_ADDRESS's)
    }
}

/// NtQueryVirtualMemory(MemoryMappedFilenameInformation) of `name` (what
/// `of_process` answered) into `buffer` (`length` bytes, the size needed
/// or written to `returned`): a UNICODE_STRING followed by its text and a
/// NUL, the status. Measured (`vq1378.c`, `view1409.c`): too short for
/// the UNICODE_STRING STATUS_INFO_LENGTH_MISMATCH, too short for the text
/// STATUS_BUFFER_OVERFLOW, each telling the size needed (a 64-bit
/// program's buffer of at least the device's part gets as much of the
/// name as fits, see `cut`); a status (no file there) the size untouched,
/// but for a 32-bit program, told 8 more than its buffer (WOW64's answer,
/// measured with a 4 KiB one), except for STATUS_INVALID_PARAMETER.
pub fn information(memory: &mut dyn GuestMemory, name: Result<String, u32>, buffer: u64, length: u32, returned: u64) -> u32 {
    // (The buffer and the out whole: a 64-bit program's may be above
    // 4 GiB, #2007.)
    let width = memory.ptr_size();
    let head = 2 * width;
    let name = match name {
        Ok(name) => name,
        Err(status) => {
            if width == 4 && returned != 0 && status != STATUS_INVALID_PARAMETER {
                let _ = memory.write_u32_at(returned, length.saturating_add(8));
            }
            return status;
        }
    };
    let text: Vec<u16> = name.encode_utf16().collect();
    let bytes = 2 * text.len() as u32;
    let needed = head + bytes + 2;
    if returned != 0 {
        let _ = memory.write_ptr_at(returned, u64::from(needed));
    }
    if length < head {
        return STATUS_INFO_LENGTH_MISMATCH;
    }
    if length < needed {
        let Some((units, device)) = cut(&text, length - head) else {
            return STATUS_BUFFER_OVERFLOW;
        };
        if width == 8 {
            write(memory, buffer, head, &text[..units], 2 * units as u32 + 2);
        }
        return if units == device { STATUS_OBJECT_PATH_INVALID } else { STATUS_BUFFER_OVERFLOW };
    }
    write(memory, buffer, head, &text, bytes + 2);
    0
}

/// The UNICODE_STRING (`maximum` bytes) and `text` with a NUL after it.
fn write(memory: &mut dyn GuestMemory, buffer: u64, head: u32, text: &[u16], maximum: u32) {
    let bytes = 2 * text.len() as u32;
    let head = u64::from(head);
    let _ = memory.write_u32_at(buffer, bytes | maximum << 16);
    if head == 16 {
        let _ = memory.write_u32_at(buffer + 4, 0);
    }
    let _ = memory.write_ptr_at(buffer + head / 2, buffer + head);
    crate::win32::unicode::write_wide_at(memory, buffer + head, text, true);
}

/// How many characters of `text` a 64-bit program's buffer with `room`
/// bytes after the UNICODE_STRING gets when too short for all, and how
/// long the device's part (`\Device\Name`, before the third backslash)
/// is: those that fit with a NUL (`MaximumLength` the room in whole
/// characters); None, nothing written, for room short of the device's
/// part and its NUL. Measured (`view1409.c`'s `short` and `device` parts,
/// the same on Server 2022 and 2025): room for the device alone is
/// STATUS_OBJECT_PATH_INVALID, more STATUS_BUFFER_OVERFLOW; a 32-bit
/// program gets the same status, its buffer untouched (WOW64 copies only a
/// whole answer).
fn cut(text: &[u16], room: u32) -> Option<(usize, usize)> {
    let device = text.iter().enumerate().filter(|&(_, &u)| u == u16::from(b'\\')).nth(2).map_or(text.len(), |(at, _)| at);
    let units = (room / 2) as usize;
    (units > device).then(|| (units - 1, device))
}

#[cfg(test)]
#[path = "mapped_name_tests.rs"]
mod tests;
