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
//!
//! The standard values (-10, -11, -12) stand for the standard handles,
//! and CloseHandle of one closes the handle and leaves none (`standard`,
//! #1231).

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

/// The standard value (-10, -11, -12) `handle` is: its index.
pub fn std_index(handle: u32) -> Option<usize> {
    match handle as i32 {
        -10 => Some(0),
        -11 => Some(1),
        -12 => Some(2),
        _ => None,
    }
}

/// Whether `handle` is a standard value whose handle the program closed
/// (#1231), or that stands for the console's standard handle the program
/// closed; or that handle itself (#1244).
pub fn is_closed_std(ctx: &ApiContext, handle: u32) -> bool {
    let shared = ctx.shared.borrow();
    if let Some(i) = std_index(handle) {
        return shared.std_closed[i] || (shared.std_handles[i] == 0 && shared.console_std_closed[i]);
    }
    crate::win32::console::std_handle_index(handle).is_some_and(|i| shared.std_closed[i] || shared.console_std_closed[i])
}

/// What becomes of a handle call on a standard value (#1231).
pub enum Standard {
    /// Answered: its value and the number of its arguments.
    Done(u64, usize),
    /// It goes on with these arguments (the standard handle in place of
    /// the value).
    Args(crate::kernel::syscall::Args),
}

/// KERNEL32's `name` with a standard value (-10, -11, -12) for its
/// handle, as Windows takes it (`std1231.c`, the same on Server 2025 and
/// 2022, 64-bit and 32-bit, with a console, pipes and files):
/// GetFileType, Get/SetHandleInformation, GetFileSizeEx,
/// FlushFileBuffers, ReadFile, WriteFile, DuplicateHandle and CloseHandle
/// work on the process's standard handle. CloseHandle closes it and
/// leaves NULL in its place: GetStdHandle answers NULL and the value is
/// no handle (ERROR_INVALID_HANDLE, `refused`), until SetStdHandle gives
/// it another. A redirected one (a pipe or file its parent gave it, or
/// SetStdHandle) is passed on in place of the value; the console's are
/// the values themselves (`console`), whose inheritance is kept here.
/// None when the call is none of these.
pub fn standard(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: &str, args: &crate::kernel::syscall::Args) -> Option<Standard> {
    let at = match name {
        "GetFileType" | "FlushFileBuffers" | "CloseHandle" | "GetHandleInformation" | "SetHandleInformation" | "GetFileSizeEx" | "ReadFile" | "WriteFile" => 0,
        "DuplicateHandle" if narrow(args.wide(0)) == Some(u32::MAX) => 1,
        _ => return None,
    };
    let handle = narrow(args.wide(at))?;
    // The console's standard handle (GetStdHandle's, #1244): its
    // inheritance is the value's.
    if let Some(index) = crate::win32::console::std_handle_index(handle) {
        if !matches!(name, "GetHandleInformation" | "SetHandleInformation") || is_closed_std(ctx, handle) {
            return None;
        }
        return console_information(ctx, memory, name, args, index);
    }
    let index = std_index(handle)?;
    let redirected = ctx.shared.borrow().std_handles[index];
    if is_closed_std(ctx, handle) {
        // No handle: `refused` answers.
        return None;
    }
    if redirected != 0 {
        if name == "CloseHandle" {
            let mut shared = ctx.shared.borrow_mut();
            shared.std_handles[index] = 0;
            shared.std_closed[index] = true;
        }
        let mut wide = args.all_wide().to_vec();
        wide[at] = u64::from(redirected);
        return Some(Standard::Args(crate::kernel::syscall::Args::from_wide(&wide, args.x64())));
    }
    // The console's own.
    if name == "CloseHandle" {
        ctx.shared.borrow_mut().std_closed[index] = true;
        return Some(Standard::Done(1, 1));
    }
    console_information(ctx, memory, name, args, index)
}

/// Get/SetHandleInformation of the console's standard handle `index`:
/// whether it is inherited.
fn console_information(ctx: &ApiContext, memory: &mut dyn crate::win32::GuestMemory, name: &str, args: &crate::kernel::syscall::Args, index: usize) -> Option<Standard> {
    match name {
        "GetHandleInformation" => {
            let inherit = !ctx.shared.borrow().std_not_inherited[index];
            let _ = memory.write_u32(args.wide(1) as u32, u32::from(inherit));
            Some(Standard::Done(1, 2))
        }
        "SetHandleInformation" => {
            // (handle, mask, flags): HANDLE_FLAG_INHERIT is all it keeps.
            if args.wide(1) & 1 != 0 {
                ctx.shared.borrow_mut().std_not_inherited[index] = args.wide(2) & 1 == 0;
            }
            Some(Standard::Done(1, 3))
        }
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
        "GetFileSizeEx" => (arg(0), 2),
        "ReadFile" | "WriteFile" => (arg(0), 5),
        _ => return None,
    };
    let handle = narrow(handle)?;
    // A standard value whose handle was closed (#1231).
    if is_closed_std(ctx, handle) {
        return Some((ERROR_INVALID_HANDLE, count));
    }
    if matches!(name, "GetFileSizeEx" | "ReadFile" | "WriteFile") {
        return None;
    }
    if is_no_handle(ctx, handle) {
        return Some((ERROR_INVALID_HANDLE, count));
    }
    match name {
        "GetFileType" | "FlushFileBuffers" if is_no_file(ctx, handle) => Some((ERROR_INVALID_HANDLE, count)),
        "FlushFileBuffers" if crate::win32::ipc::is_pipe_read_end(ctx, handle) => Some((ERROR_ACCESS_DENIED, count)),
        "SetHandleInformation" if handle >= 0xFFFF_FFFE => Some((ERROR_ACCESS_DENIED, count)),
        _ => None,
    }
}
