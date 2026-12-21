//! A value that is no handle (#1223): a handle already closed, a value
//! never handed out, NULL. On Windows every handle call fails with
//! ERROR_INVALID_HANDLE for it (`handle1223.c`, the same on Server 2025
//! and 2022, 64-bit and 32-bit): GetFileType answers FILE_TYPE_UNKNOWN,
//! GetHandleInformation, SetHandleInformation, FlushFileBuffers,
//! DuplicateHandle and CloseHandle fail. A child's standard handle that
//! is its parent's value without the handle behind it (#1209) is one.
//!
//! OTW cannot tell every value apart (its objects are numbered by many
//! tables), so it names no handle only where it knows: NULL, a handle the
//! program closed (`sync`), and an unknown value where OTW numbers its
//! files (`crt`) or its kernel objects (`kobj`). Beside them the
//! measurement decided what is no file: the pseudo handles (-1 the
//! process, -2 the thread) and an event, mutex, semaphore, timer, process
//! or thread are FILE_TYPE_UNKNOWN with ERROR_INVALID_HANDLE and cannot
//! be flushed; SetHandleInformation of a pseudo handle is
//! ERROR_ACCESS_DENIED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{kobj, ApiContext};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;

/// The values OTW numbers its files with (`crt::register_file`).
const FILES: std::ops::Range<u32> = 0x0070_0000..0x0071_0000;

/// Whether `handle` is no handle of this process (see the module).
pub fn is_no_handle(ctx: &ApiContext, handle: u32) -> bool {
    if handle == 0 || crate::win32::sync::was_closed(ctx, handle) {
        return true;
    }
    let numbered = FILES.contains(&handle) || (kobj::FIRST_HANDLE..kobj::FIRST_HANDLE + 0x100_0000).contains(&handle);
    if !numbered {
        return false;
    }
    let pid = ctx.shared.borrow().pid;
    !crate::win32::spawn::is_own(ctx, handle) && !kobj::with(|k| k.owns(pid, handle))
}

/// Whether `handle` is an object that is no file: a pseudo handle, or an
/// event, mutex, semaphore, timer, process or thread.
fn is_no_file(ctx: &ApiContext, handle: u32) -> bool {
    if handle >= 0xFFFF_FFFE {
        return true;
    }
    let pid = ctx.shared.borrow().pid;
    ctx.shared.borrow().sync.objects.contains_key(&handle) || kobj::with(|k| k.sync_kind(pid, handle).is_some())
}

/// A handle argument as OTW numbers handles: a 64-bit program's -1 is
/// all ones too; a value above 32 bits is none of OTW's (None).
fn narrow(value: u64) -> Option<u32> {
    match value >> 32 {
        0 => Some(value as u32),
        0xFFFF_FFFF if value as u32 >= 0x8000_0000 => Some(value as u32),
        _ => None,
    }
}

/// Whether KERNEL32's `name` fails for its handle as Windows does (see
/// the module): its error and the number of its arguments (it returns
/// 0, FALSE or FILE_TYPE_UNKNOWN), or None to go on as before.
pub fn refused(ctx: &ApiContext, name: &str, args: &[u64]) -> Option<(u32, usize)> {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    let (handle, count) = match name {
        "GetFileType" | "FlushFileBuffers" | "CloseHandle" => (arg(0), 1),
        "GetHandleInformation" => (arg(0), 2),
        "SetHandleInformation" => (arg(0), 3),
        // (Of this process's own: its source process the pseudo handle.)
        "DuplicateHandle" if narrow(arg(0)) == Some(u32::MAX) => (arg(1), 7),
        _ => return None,
    };
    let handle = narrow(handle)?;
    if is_no_handle(ctx, handle) {
        return Some((ERROR_INVALID_HANDLE, count));
    }
    match name {
        "GetFileType" | "FlushFileBuffers" if is_no_file(ctx, handle) => Some((ERROR_INVALID_HANDLE, count)),
        "SetHandleInformation" if handle >= 0xFFFF_FFFE => Some((ERROR_ACCESS_DENIED, count)),
        _ => None,
    }
}
