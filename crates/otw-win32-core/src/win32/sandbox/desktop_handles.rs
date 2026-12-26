//! KERNEL32's and NTDLL's handle functions on a window station's or a
//! desktop's handle (#2338, #2261): until here nothing answered
//! GetHandleInformation of one and the program was ended.
//!
//! What Windows answers (`scripts/windows-oracle/gui2261b.c`, the same on
//! Server 2025 and 2022, 64-bit and 32-bit; replayed by
//! `desktop_handles_tests` from `win32/testdata/gui2261b-windows.txt`):
//!
//! - GetHandleInformation: TRUE and the flags SetHandleInformation gave
//!   the handle (HANDLE_FLAG_INHERIT 1, HANDLE_FLAG_PROTECT_FROM_CLOSE 2;
//!   none at first). SetHandleInformation: TRUE.
//! - GetFileType: FILE_TYPE_UNKNOWN with ERROR_INVALID_HANDLE.
//! - CloseHandle of a window station's handle closes it, as
//!   CloseWindowStation does. Of the handle of the process's own window
//!   station it fails with ERROR_INVALID_HANDLE and the handle stays
//!   (CloseWindowStation: ERROR_BUSY). Of a desktop's handle it fails
//!   with ERROR_INVALID_HANDLE and the handle stays, the thread's desktop
//!   or not: only CloseDesktop closes one (ERROR_BUSY for the thread's).
//!   A handle protected from close: ERROR_INVALID_HANDLE from all three.
//! - NtQueryObject: ObjectBasicInformation's 56 bytes with the
//!   attributes (OBJ_INHERIT 2, OBJ_PROTECT_CLOSE 1) and the access
//!   granted; ObjectNameInformation `\Sessions\<n>\Windows\WindowStations\
//!   <name>` for a window station and `\<name>` for a desktop;
//!   ObjectTypeInformation "WindowStation" or "Desktop"; a buffer too
//!   small STATUS_INFO_LENGTH_MISMATCH with the length needed.
//! - Once closed the value is no handle: ERROR_INVALID_HANDLE and
//!   STATUS_INVALID_HANDLE from everything (`no_handle`).
//!
//! OTW's differences: every handle to WinSta0 and to its Default desktop
//! is one value in a process (`desktop`), so a second handle a program
//! opened to them is "in use" too; the access NtQueryObject says is
//! every right (the process's own station's and desktop's on Windows:
//! 0xF037F, 0xF01FF), whatever was asked when the handle was opened.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::desktop::{process_desktop, process_station, Object};
use super::{pid, set_error, with, Registry, ERROR_INVALID_HANDLE};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const HANDLE_FLAG_INHERIT: u32 = 1;
const HANDLE_FLAG_PROTECT_FROM_CLOSE: u32 = 2;
const OBJ_PROTECT_CLOSE: u32 = 1;
const OBJ_INHERIT: u32 = 2;
const STATUS_INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
/// WINSTA_ALL_ACCESS and DESKTOP_ALL_ACCESS with the standard rights.
const STATION_ACCESS: u32 = 0x000F_037F;
const DESKTOP_ACCESS: u32 = 0x000F_01FF;
/// OBJECT_BASIC_INFORMATION's size, the same in both widths.
const BASIC_SIZE: u32 = 56;
/// The session OTW's processes are in.
const SESSION: u32 = 1;

/// The stack arguments of the calls answered here.
fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CloseHandle" | "GetFileType" => 1,
        "GetHandleInformation" => 2,
        "SetHandleInformation" => 3,
        "NtQueryObject" => 5,
        _ => return None,
    })
}

/// Whether `name` is one of the calls answered here for such a handle.
pub fn serves(name: &str) -> bool {
    arg_count(name).is_some()
}

/// The HANDLE_FLAG_* bits of `pid`'s handle.
fn flags(r: &Registry, pid: u32, handle: u32) -> u32 {
    r.objects.handle_flags.get(&(pid, handle)).copied().unwrap_or(0)
}

/// Whether `pid`'s handle is protected from close.
pub(super) fn protected(r: &Registry, pid: u32, handle: u32) -> bool {
    flags(r, pid, handle) & HANDLE_FLAG_PROTECT_FROM_CLOSE != 0
}

/// Whether `pid`'s handle is to the window station the process is on or
/// to a desktop one of its threads is on: such a handle stays open.
pub(super) fn in_use(r: &Registry, pid: u32, handle: u32) -> bool {
    match r.objects.resolve(pid, handle) {
        Some(Object::Station(id)) => process_station(r, pid) == id,
        Some(Object::Desktop(id)) => {
            process_desktop(r, pid) == id || r.processes.get(&pid).is_some_and(|e| e.thread_desktops.values().any(|&d| d == id))
        }
        None => false,
    }
}

/// The name NtQueryObject gives `object`: a window station's is in its
/// session's directory, a desktop's is its own name after a backslash.
fn object_path(r: &Registry, object: Object) -> String {
    match object {
        Object::Station(_) => format!("\\Sessions\\{SESSION}\\Windows\\WindowStations\\{}", r.objects.name(object)),
        Object::Desktop(_) => format!("\\{}", r.objects.name(object)),
    }
}

/// The name of `object`'s type.
fn type_name(object: Object) -> &'static str {
    match object {
        Object::Station(_) => "WindowStation",
        Object::Desktop(_) => "Desktop",
    }
}

/// A UNICODE_STRING at `at` followed, `header` bytes on, by its text and
/// a terminator: the bytes, for a program whose pointers are `ptr` wide.
fn counted_string(text: &str, at: u64, header: u32, ptr: u32) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let length = (units.len() * 2) as u16;
    let mut bytes = vec![0u8; header as usize];
    bytes[0..2].copy_from_slice(&length.to_le_bytes());
    bytes[2..4].copy_from_slice(&(length + 2).to_le_bytes());
    let buffer = at + u64::from(header);
    if ptr == 8 {
        bytes[8..16].copy_from_slice(&buffer.to_le_bytes());
    } else {
        bytes[4..8].copy_from_slice(&(buffer as u32).to_le_bytes());
    }
    bytes.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    bytes.extend([0, 0]);
    bytes
}

/// NtQueryObject's answer for `class` (0 basic, 1 name, 2 type) in a
/// buffer at `at`: its bytes, or None for a class not answered here.
fn query(r: &Registry, pid: u32, handle: u32, object: Object, class: u32, at: u64, ptr: u32) -> Option<Vec<u8>> {
    Some(match class {
        0 => {
            let held = flags(r, pid, handle);
            let attributes =
                if held & HANDLE_FLAG_INHERIT != 0 { OBJ_INHERIT } else { 0 } | if held & HANDLE_FLAG_PROTECT_FROM_CLOSE != 0 { OBJ_PROTECT_CLOSE } else { 0 };
            let access = match object {
                Object::Station(_) => STATION_ACCESS,
                Object::Desktop(_) => DESKTOP_ACCESS,
            };
            let mut bytes = vec![0u8; BASIC_SIZE as usize];
            bytes[0..4].copy_from_slice(&attributes.to_le_bytes());
            bytes[4..8].copy_from_slice(&access.to_le_bytes());
            // HandleCount and PointerCount: this handle.
            bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
            bytes[12..16].copy_from_slice(&1u32.to_le_bytes());
            bytes
        }
        // OBJECT_NAME_INFORMATION: a UNICODE_STRING and its text.
        1 => counted_string(&object_path(r, object), at, 2 * ptr, ptr),
        // OBJECT_TYPE_INFORMATION: the type's name first, its text after
        // the structure (0x68 bytes in a 64-bit program, 0x60 in a
        // 32-bit one).
        2 => counted_string(type_name(object), at, if ptr == 8 { 0x68 } else { 0x60 }, ptr),
        _ => return None,
    })
}

/// A handle function called with a window station's or a desktop's
/// handle (see the module); None for any other call or handle.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let at = |i: usize| args.get(i).copied().unwrap_or(0);
    let handle = crate::win32::no_handle::narrow(at(0))?;
    let me = pid(ctx);
    let object = with(|r| r.objects.resolve(me, handle))?;
    let done = |value: u32| Some(ApiOutcome::new(value, count));
    let fail = |code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::new(0, count))
    };
    match name {
        "GetHandleInformation" => {
            let held = with(|r| flags(r, me, handle));
            let _ = memory.write_u32_at(at(1), held);
            done(1)
        }
        // (handle, mask, flags)
        "SetHandleInformation" => {
            let (mask, new) = (at(1) as u32, at(2) as u32);
            let known = HANDLE_FLAG_INHERIT | HANDLE_FLAG_PROTECT_FROM_CLOSE;
            with(|r| {
                let held = flags(r, me, handle);
                r.objects.handle_flags.insert((me, handle), ((held & !mask) | (new & mask)) & known);
            });
            done(1)
        }
        "GetFileType" => fail(ERROR_INVALID_HANDLE),
        "CloseHandle" => {
            let closed = with(|r| {
                if protected(r, me, handle) || in_use(r, me, handle) || matches!(object, Object::Desktop(_)) {
                    return false;
                }
                r.objects.close(me, handle)
            });
            if closed {
                done(1)
            } else {
                fail(ERROR_INVALID_HANDLE)
            }
        }
        // (handle, class, buffer, its length, &length needed)
        "NtQueryObject" => {
            let (class, buffer, room, needed_at) = (at(1) as u32, at(2), at(3) as u32, at(4));
            let ptr = memory.ptr_size();
            let bytes = with(|r| query(r, me, handle, object, class, buffer, ptr))?;
            let needed = bytes.len() as u32;
            if needed_at != 0 {
                let _ = memory.write_u32_at(needed_at, needed);
            }
            // (The basic information's length is its size exactly.)
            if room < needed || (class == 0 && room != needed) || buffer == 0 {
                return done(STATUS_INFO_LENGTH_MISMATCH);
            }
            let _ = memory.write_bytes_at(buffer, &bytes);
            done(0)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "desktop_handles_tests.rs"]
mod tests;
